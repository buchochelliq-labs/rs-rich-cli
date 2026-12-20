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
//! **Without a graphics protocol** the view is drawn in block characters
//! (`[media] blocks`: half blocks, quadrants or sextants; rs-rich-art's
//! [`color_cells_with`]), from frames half the size: the page's colours,
//! its bars and its pictures, as Chrome paints them. Its small marks stay
//! marks ([`Pooling::Marks`]): a list's bullet, a link's underline or a
//! rule a pixel high is drawn in its ink, not as a tint of the ground. Text in block
//! characters cannot be read, so the page's text is not drawn from the
//! frame: each block of the model is written as terminal text where
//! Chrome drew it, in its own colour on the colour the frame has under
//! it ([`text_layer`]).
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
use rich_art::cells::{CellGlyphs, ColorCell, Pooling, color_cells_with};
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

/// The fraction of the viewport's size the frames are asked for when the
/// view is drawn in block characters: four pixels a cell across, nine
/// down. Half, not less: a mark a pixel or two across (a bullet, an
/// underline) is still ink in a frame this size, where a smaller one has
/// already averaged it into the ground before the cells see it.
pub const CELLS_SCALE: f64 = 0.5;

/// The fraction of the viewport's size the view's frames are asked for,
/// through `pixels`.
pub fn frame_scale(pixels: Pixels) -> f64 {
    if pixels == Pixels::Cells {
        CELLS_SCALE
    } else {
        1.0
    }
}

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

/// A frame as block cells, twice: as the view draws it, its small marks
/// kept ([`Pooling::Marks`]), and as the [text layer](text_layer) reads
/// it, each cell's pixels averaged ([`Pooling::Mean`]): where the page's
/// text has ink and what its ground is are read from the averages, which
/// a word's strokes do not tip over, as they would a cell whose marks
/// were kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cells {
    /// What is drawn.
    pub shown: Vec<Vec<ColorCell>>,
    /// What the text layer reads.
    pub read: Vec<Vec<ColorCell>>,
}

impl Cells {
    /// Whether there are none: no frame yet.
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}

/// The cells drawn under the text layer's `runs`: the frame's, its marks
/// kept, but for the cell each side of a run, which is averaged as the
/// text layer reads it. A word's own picture runs a pixel or two past its
/// box; kept as a mark, it would stand beside the written word as a bar.
fn beside_text(cells: &Cells, runs: &[TextRun]) -> Vec<Vec<ColorCell>> {
    let mut drawn = cells.shown.clone();
    for run in runs {
        let (Some(line), Some(read)) = (drawn.get_mut(run.row), cells.read.get(run.row)) else {
            continue;
        };
        let after = run.column + cell_len(&run.text);
        for column in [run.column.checked_sub(1), Some(after)]
            .into_iter()
            .flatten()
        {
            if let (Some(cell), Some(mean)) = (line.get_mut(column), read.get(column)) {
                *cell = *mean;
            }
        }
    }
    drawn
}

/// The pixel view's state: its tilers, the pace frames keep within the
/// byte budget, the frame waiting for room, and what was sent.
#[derive(Debug)]
pub struct Screen {
    rows: ScrollTiler,
    grid: Tiler,
    /// The grid's tile size in cells.
    grid_tile: (usize, usize),
    pacer: Pacer,
    waiting: Option<Arc<rich_embed::ScreencastFrame>>,
    /// The frame as block cells, when the view is drawn in cells.
    cells: Rc<Cells>,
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
    /// The block characters a view in cells is drawn with.
    pub glyphs: CellGlyphs,
    /// How the terminal's pictures are encoded, to count what a frame's
    /// tiles cost; `None` estimates it.
    pub encoding: Option<rich_art::picture::PictureEncoding>,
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
            grid_tile: rich_art::tiles::TILE_CELLS,
            pacer: Pacer::new(Pixels::Kitty, 1, 1),
            waiting: None,
            cells: Rc::default(),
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
        let (changed, bytes) = if cut.pixels == Pixels::Cells {
            self.tiles.clear();
            let pooled = |pooling| color_cells_with(frame, cut.cols, cut.rows, cut.glyphs, pooling);
            self.cells = Rc::new(Cells {
                shown: pooled(Pooling::Marks),
                read: pooled(Pooling::Mean),
            });
            // About forty bytes a cell: two colours and a character.
            (cut.cols * cut.rows, (cut.cols * cut.rows * 40) as u64)
        } else if cut.pixels == Pixels::Kitty {
            let (top, phase) = cut.row();
            let changed = self
                .rows
                .update(frame, cut.cols, cut.rows, cut.cell, top, phase);
            // What the tiles cost is counted, not guessed: text shrinks
            // tenfold in the terminal's compression and a video's frame
            // hardly at all, and the budget is for the bytes sent. The
            // escapes made here are the ones the painter writes.
            let view = ImageView::new()
                .pixels(Pixels::Kitty)
                .fit(ImageFit::Stretch);
            let bytes = match cut.encoding {
                Some(encoding) => changed
                    .iter()
                    .filter_map(|&i| self.rows.tiles().get(i))
                    .filter_map(|tile| {
                        tile.picture
                            .prepared_len_with_context(view, tile.cols, tile.rows, encoding)
                    })
                    .map(|len| len as u64)
                    .sum(),
                None => self.rows.estimate(&changed, Pixels::Kitty, cut.cell),
            };
            self.tiles = self.rows.tiles().to_vec();
            (changed.len(), bytes)
        } else {
            // Sixel and iTerm2 pictures are drawn over the cells, and a
            // frame may hold only so many of them (intuiTUIve keeps its
            // cells past 128): at most eight tiles a side.
            let tile = (cut.cols.div_ceil(8).max(8), cut.rows.div_ceil(8).max(4));
            if self.grid_tile != tile {
                self.grid_tile = tile;
                self.grid = Tiler::new(tile.0, tile.1);
            }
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

/// Whether the pixel view can show: always, through a graphics protocol
/// or in block characters.
pub fn available(_b: Browser) -> bool {
    true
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
    b.screen_cells.set(Rc::default());
    b.screen_stats.set(ScreenStats::default());
    b.selection.set(None);
}

/// Another tab is coming in front: what the view holds is the tab
/// left's. Its tiles go (the new tab's pixels are never drawn over
/// them, nor they under its page), the keyboard comes back from the
/// page, and theatre mode ends, back in the view it was entered from.
pub(crate) fn left_tab(b: Browser) {
    invalidate(b);
    b.page_keys.set(false);
    b.pixel_focus.set(None);
    b.pixel_target.set(None);
    b.pixel_scrolling.set(false);
    b.screen_at.set(0.0);
    if let Some((_, from)) = b.theatre.get_untracked() {
        b.theatre.set(None);
        b.send(Command::Theatre(None));
        if from != crate::config::View::Pixels {
            b.view.set(from);
        }
    }
}

/// The terminal's cell size, as the tiles are cut for it: what it
/// reported, else the conventional guess.
fn cell_pixels() -> CellPixels {
    rich_intuituive::cell_pixels()
        .get_untracked()
        .map(|(w, h)| CellPixels::new(w.into(), h.into()))
        .unwrap_or_default()
}

/// Enter or leave theatre mode: the video the media keys work on fills
/// the page area (the frames are of its box only, fitted to the view
/// with its shape kept), in whichever way the view is drawn. Leaving goes
/// back to the view it was entered from.
pub fn theatre(b: Browser) {
    if let Some((_, from)) = b.theatre.get_untracked() {
        b.theatre.set(None);
        b.send(Command::Theatre(None));
        invalidate(b);
        if from != crate::config::View::Pixels {
            b.view.set(from);
        }
        b.say("left theatre mode");
        return;
    }
    let Some((node, _)) = crate::app::current_media(b) else {
        return;
    };
    let rect = b.page.with_untracked(|p| {
        p.as_ref()?
            .media
            .iter()
            .find(|m| m.node == node)
            .map(|m| m.rect)
            .filter(|r| !r.is_empty())
    });
    let Some(rect) = rect else {
        b.say("[warning]The video is not on the page yet.[/]");
        return;
    };
    let from = b.view.get_untracked();
    b.theatre.set(Some((rect, from)));
    b.page_keys.set(false);
    b.hints.set(None);
    b.selection.set(None);
    b.send(Command::Theatre(Some(rect)));
    if from == crate::config::View::Pixels {
        invalidate(b);
    } else {
        b.view.set(crate::config::View::Pixels);
    }
    let keys = b
        .keymap
        .with_untracked(|k| crate::actions::keys_label(k, "media.theatre"));
    b.say(format!(
        "theatre mode · {} or Esc leaves",
        crate::clean::markup(&keys)
    ));
}

/// The cells a box of `width` x `height` CSS pixels takes in a view of
/// `cols` x `rows` cells with its shape kept, and where: columns, rows,
/// first column, first row.
pub fn fitted(width: f64, height: f64, cols: usize, rows: usize) -> (usize, usize, usize, usize) {
    let (cw, ch) = (f64::from(CELL.0), f64::from(CELL.1));
    if width <= 0.0 || height <= 0.0 {
        return (cols, rows, 0, 0);
    }
    // The view's own shape, in CSS pixels.
    let (view_w, view_h) = (cols as f64 * cw, rows as f64 * ch);
    let scale = (view_w / width).min(view_h / height);
    let across = ((width * scale / cw).round() as usize).clamp(1, cols);
    let down = ((height * scale / ch).round() as usize).clamp(1, rows);
    (across, down, (cols - across) / 2, (rows - down) / 2)
}

/// A screencast frame for the pixel view: cut into tiles and shown, if
/// the view shows and the budget lets it through; else it waits
/// (`retry`).
pub fn frame(b: Browser, frame: &Arc<rich_embed::ScreencastFrame>) {
    if b.view.get_untracked() != crate::config::View::Pixels {
        return;
    }
    let (cols, rows) = b.viewport.get_untracked();
    let rows = rows.saturating_sub(CHROME_ROWS);
    let theatre = b.theatre.get_untracked().map(|(rect, _)| rect);
    // A frame can already be in the producer/UI queue when the view resizes.
    // Known source dimensions must match the new pixel-coordinate viewport;
    // legacy engines with unknown metadata retain their existing behavior.
    let expected = (
        u32::from(cols.max(20)) * CELL.0,
        u32::from(rows.max(5)) * CELL.1,
    );
    // (A frame of theatre mode's box says the box's size, and is checked
    // by its shape below.)
    if theatre.is_none()
        && ((frame.meta.device_width > 0.0 && frame.meta.device_width != f64::from(expected.0))
            || (frame.meta.device_height > 0.0
                && frame.meta.device_height != f64::from(expected.1)))
    {
        return;
    }
    // In theatre mode the frame is the video's box: it takes the cells
    // that keep its shape, in the middle of the view, and a frame of the
    // whole viewport (one painted before the mode was entered) is not it.
    let (across, down, left, above) = match theatre {
        Some(rect) => {
            let pixels = &frame.pixels;
            let shape = f64::from(pixels.width()) / f64::from(pixels.height().max(1));
            let wanted = rect.width / rect.height.max(1.0);
            if (shape / wanted - 1.0).abs() > 0.08 {
                return;
            }
            fitted(rect.width, rect.height, cols.into(), rows.into())
        }
        None => (cols.into(), rows.into(), 0, 0),
    };
    if b.screen_offset.get_untracked() != (left, above) {
        b.screen_offset.set((left, above));
    }
    let cut = Cut {
        pixels: b.pixels.get_untracked(),
        cols: across,
        rows: down,
        cell: cell_pixels(),
        scroll_y: if theatre.is_some() {
            0.0
        } else {
            frame.meta.scroll_y
        },
        glyphs: b.config.with_untracked(|c| c.blocks()),
        encoding: Some(b.presentation.encoding(cell_pixels())),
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
        if cut.pixels == Pixels::Cells {
            b.screen_cells.set(screen.cells.clone());
        } else {
            b.screen_tiles.set(screen.tiles());
        }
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
        if b.pixel_target.with_untracked(Option::is_none) {
            // Where the page is, which is short of the target at its end.
            b.chrome_y.set(b.chrome_read.get_untracked());
        }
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
    let mut found: Vec<(Rect, String)> = text_boxes(page)
        .into_iter()
        .filter(|text_box| crosses(&text_box.rect, &area))
        .map(|text_box| (text_box.rect, text_box.text()))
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
    let mut found: Vec<(Rect, String)> = block_matches(page, query)
        .into_iter()
        .flat_map(|(_, found)| found)
        .collect();
    found.sort_by(reading_order);
    found
}

/// [`matches`] by box of text: each box that holds `query`, with its
/// matches.
fn block_matches(page: &Page, query: &str) -> Vec<(Rect, Vec<(Rect, String)>)> {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for block in text_boxes(page) {
        let mut found: Vec<(Rect, String)> = Vec::new();
        let text = block.text();
        let lower = text.to_lowercase();
        // The same place in the text as written, where lower-casing
        // kept its length; else the box's start, once.
        let same = lower.len() == text.len();
        let total = text.chars().count();
        let mut from = 0;
        while let Some(at) = lower[from..].find(&needle).map(|at| at + from) {
            from = at + needle.len();
            if !same || !text.is_char_boundary(at) || !text.is_char_boundary(from) {
                found.push((block.rect, text.trim().to_string()));
                break;
            }
            let before = text[..at].chars().count();
            let word = &text[at..from];
            found.push((
                word_box(&block.rect, total, before, word.chars().count()),
                word.to_string(),
            ));
        }
        if !found.is_empty() {
            out.push((block.rect, found));
        }
    }
    out
}

/// Where in `rect`, a box of `total` characters of text, the `len`
/// characters after the first `before` are, about: the model has a box's
/// text and its rectangle, not each word's. One line of text is as tall
/// as its box and its characters 5/12 of that wide; more lines share the
/// box's height evenly and fill its width, as wrapped text nearly does.
pub fn word_box(rect: &Rect, total: usize, before: usize, len: usize) -> Rect {
    /// A line's height over a character's width, for text as pages set
    /// it: 1.2 em over half an em.
    const LINE_OVER_CHARACTER: f64 = 2.4;
    if total == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return *rect;
    }
    let n = total as f64;
    // Text that fills its box: its characters' area is the box's.
    let character = (rect.width * rect.height / (LINE_OVER_CHARACTER * n)).sqrt();
    let lines = ((rect.height / (LINE_OVER_CHARACTER * character)).round() as usize).max(1);
    if lines == 1 {
        let character = (rect.height / LINE_OVER_CHARACTER).min(rect.width / n);
        let x = (before as f64 * character).min((rect.width - character).max(0.0));
        return Rect::new(
            rect.x + x,
            rect.y,
            (len as f64 * character).min(rect.width - x).max(1.0),
            rect.height,
        );
    }
    let per = total.div_ceil(lines).max(1);
    let (line, along) = ((before / per).min(lines - 1), before % per);
    let (character, height) = (rect.width / per as f64, rect.height / lines as f64);
    let x = along as f64 * character;
    Rect::new(
        rect.x + x,
        rect.y + line as f64 * height,
        (len as f64 * character).min(rect.width - x).max(1.0),
        height,
    )
}

/// Ask the browser where find's text is, while the pixel view shows the
/// page: [`places`] then has each word where it is painted.
pub(crate) fn ask_found(b: Browser) {
    if b.view.get_untracked() != crate::config::View::Pixels {
        return;
    }
    match b.find.get_untracked() {
        Some(query) => {
            b.send(Command::FindText(query));
        }
        None => b.painted.set((String::new(), Vec::new())),
    }
}

/// Where `query` is in `page`: as the browser laid it out when it has
/// said (`found`, the answer to `Command::FindText`), else by the model's boxes
/// ([`matches`]), in reading order. A box of the model's text that holds
/// the words and that the browser gave no place in keeps the model's
/// matches: the browser's walk does not reach every text the model reads
/// (a frame's, a shadow tree's), so its answer adds to the model's and
/// does not take from it.
pub fn places(
    page: &Page,
    query: &str,
    found: &(String, Vec<(Rect, String)>),
) -> Vec<(Rect, String)> {
    if !query.is_empty() && found.0 == query && !found.1.is_empty() {
        let mut places = found.1.clone();
        for (block, matched) in block_matches(page, query) {
            let answered = found.1.iter().any(|(rect, _)| {
                let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
                x >= block.x - 2.0
                    && x <= block.right() + 2.0
                    && y >= block.y - 2.0
                    && y <= block.bottom() + 2.0
            });
            if !answered {
                places.extend(matched);
            }
        }
        places.sort_by(reading_order);
        return places;
    }
    matches(page, query)
}

/// Go to find's next match (or the one before): scroll it into view,
/// three rows from the top, and say which it is.
pub fn find_step(b: Browser, forward: bool, cx: &mut Ctx) {
    let found = b.page.with_untracked(|p| {
        let query = b.find.get_untracked().unwrap_or_default();
        p.as_ref()
            .map(|p| b.painted.with_untracked(|found| places(p, &query, found)))
            .unwrap_or_default()
    });
    if found.is_empty() {
        cx.toast("[warning]No matches.[/]");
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

/// The style of a hint's label, as the projection draws it: the theme's
/// `hint` role. These are theme styles' names, looked up when drawn.
const HINT: &str = crate::layout::HINT_STYLE;
/// The part of a hint's label already typed.
const HINT_TYPED: &str = "hint.typed";
/// Find's match.
const FOUND: &str = crate::layout::FIND_CURRENT_STYLE;
/// Selected text.
const SELECTED: &str = "selection";

/// What the labels are made from.
#[derive(Clone, Copy, Debug)]
pub struct Marks<'a> {
    /// The link hints under way.
    pub hints: Option<&'a crate::app::Hints>,
    /// Find's query and which match is current.
    pub find: Option<(&'a str, usize)>,
    /// Where the browser said find's text is, if it has: see [`places`].
    pub found: Option<&'a (String, Vec<(Rect, String)>)>,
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
        let found = match marks.found {
            Some(said) => places(page, query, said),
            None => matches(page, query),
        };
        // The row that holds the middle of the word's line: a line drawn
        // across two rows is marked on the one with more of it.
        let ch = f64::from(CELL.1);
        if let Some((rect, text)) = found.get(at % found.len().max(1))
            && let Some((column, row)) = cell_of(
                page,
                &Rect::new(
                    rect.x,
                    rect.y + rect.height.min(2.0 * ch) / 2.0,
                    rect.width,
                    ch,
                ),
                top,
                cols,
                rows,
            )
        {
            let room = cols.saturating_sub(column).max(1);
            let shown: String = text.chars().take(query.chars().count().max(1)).collect();
            // The word's own cell, not its box's corner.
            let column = ((rect.x / f64::from(CELL.0)).round().max(0.0) as usize)
                .max(column)
                .min(cols.saturating_sub(1));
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

/// One run of terminal text written over the block cells: where it is,
/// what it says and how it is styled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextRun {
    /// The view's row.
    pub row: usize,
    /// The view's first column of it.
    pub column: usize,
    /// Its text.
    pub text: String,
    /// The text's colour.
    pub fg: [u8; 3],
    /// The colour under it: the frame's, where the text is.
    pub bg: [u8; 3],
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// The terminal's own colour its text is in, by name, when it is one
    /// (a meter's band: `green`, `yellow`, `red`, as the theme has them):
    /// drawn in that, not in [`fg`](Self::fg).
    pub ink: Option<&'static str>,
}

fn luma(c: [u8; 3]) -> u32 {
    (299 * u32::from(c[0]) + 587 * u32::from(c[1]) + 114 * u32::from(c[2])) / 1000
}

fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    (0..3)
        .map(|c| (i32::from(a[c]) - i32::from(b[c])).unsigned_abs().pow(2))
        .sum()
}

/// A CSS colour (`rgb(…)`, `rgba(…)`) as red, green and blue; `None` for
/// another form or a transparent one.
fn css_rgb(css: &str) -> Option<[u8; 3]> {
    let css = css.trim();
    let inner = css
        .strip_prefix("rgba(")
        .or_else(|| css.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .ok()?;
    if parts.len() < 3 || parts.get(3).is_some_and(|a| *a < 0.1) {
        return None;
    }
    Some([
        parts[0].clamp(0.0, 255.0) as u8,
        parts[1].clamp(0.0, 255.0) as u8,
        parts[2].clamp(0.0, 255.0) as u8,
    ])
}

/// The colour the frame has under text of colour `ink` over the cells
/// from `column`, `row`, `width` across and `height` down: of each cell's
/// two colours the one further from the ink, and of those the middle one,
/// channel by channel. With no ink known, the cells' own middle colour.
fn ground(
    cells: &[Vec<ColorCell>],
    (column, row): (usize, usize),
    (width, height): (usize, usize),
    ink: Option<[u8; 3]>,
) -> Option<[u8; 3]> {
    let mut found: Vec<[u8; 3]> = Vec::new();
    for line in cells.iter().skip(row).take(height.max(1)) {
        for cell in line.iter().skip(column).take(width.max(1)) {
            found.push(match ink {
                Some(ink) if distance(cell.fg, ink) > distance(cell.bg, ink) => cell.fg,
                Some(_) => cell.bg,
                // The larger part of a cell is its background more often
                // than not.
                None => cell.bg,
            });
        }
    }
    if found.is_empty() {
        return None;
    }
    // Under text the frame is the ground tinted by the ink (a small
    // picture of the words): of the colours found, one well on the far
    // side from the ink is the ground itself.
    if let Some(ink) = ink {
        found.sort_by_key(|c| distance(*c, ink));
        return Some(found[found.len() * 9 / 10]);
    }
    let middle = |c: usize| {
        let mut values: Vec<u8> = found.iter().map(|p| p[c]).collect();
        values.sort_unstable();
        values[values.len() / 2]
    };
    Some([middle(0), middle(1), middle(2)])
}

/// Text of colour `ink` (the page's, when it says) that can be read on
/// `ground`: the page's colour where it stands out, else black or white.
fn readable(ink: Option<[u8; 3]>, ground: [u8; 3]) -> [u8; 3] {
    match ink {
        Some(ink) if luma(ink).abs_diff(luma(ground)) >= 70 => ink,
        _ if luma(ground) >= 128 => [20, 20, 20],
        _ => [240, 240, 240],
    }
}

/// A box of the page's text: where it is in the document, and its runs.
/// A block is one; so is each cell of a table (a page laid out in tables
/// has all its text in cells).
#[derive(Clone, Copy, Debug)]
pub struct TextBox<'a> {
    /// Its box, in CSS pixels of the document.
    pub rect: Rect,
    /// Its text.
    pub runs: &'a [crate::model::Run],
    /// A heading, or a table's header cell.
    pub heading: bool,
    /// Preformatted: its lines are kept.
    pub code: bool,
    /// A list item's marker (`•`, `1.`): text Chrome paints before it.
    pub marker: &'a str,
}

impl TextBox<'_> {
    /// Its text.
    pub fn text(&self) -> String {
        crate::model::plain(self.runs)
    }
}

/// The boxes of `page`'s text Chrome shows, in the page's order.
pub fn text_boxes(page: &Page) -> Vec<TextBox<'_>> {
    let mut out = Vec::new();
    for block in &page.blocks {
        if block.stack.covered {
            continue;
        }
        match &block.kind {
            crate::model::BlockKind::Table(table) => {
                for cell in table.rows.iter().flatten() {
                    if !cell.rect.is_empty() && !cell.runs.is_empty() {
                        out.push(TextBox {
                            rect: cell.rect,
                            runs: &cell.runs,
                            heading: cell.header,
                            code: false,
                            marker: "",
                        });
                    }
                }
            }
            kind => {
                if !block.rect.is_empty() && !block.runs.is_empty() {
                    out.push(TextBox {
                        rect: block.rect,
                        runs: &block.runs,
                        heading: matches!(kind, crate::model::BlockKind::Heading(_)),
                        code: matches!(kind, crate::model::BlockKind::Code),
                        marker: match kind {
                            crate::model::BlockKind::ListItem { marker, .. } => marker.trim(),
                            _ => "",
                        },
                    });
                }
            }
        }
    }
    out
}

/// The page's text as terminal text over the block cells of a view of
/// `cols` x `rows` cells whose first row is `top` CSS pixels down the
/// document: each box of the model's text where Chrome drew it, wrapped
/// to its box, in its own colour on the colour the frame has under it. A
/// line too long for its box runs on to its right while no other box is
/// there; text with no room left ends in `…`. A button or a link whose
/// words are in no box shows its name; a text field its value, or its
/// name.
pub fn text_layer(
    page: &Page,
    cells: &[Vec<ColorCell>],
    top: f64,
    cols: usize,
    rows: usize,
) -> Vec<TextRun> {
    // Each box in cells, when it has text and is in the view.
    struct Boxed {
        column: usize,
        row: usize,
        width: usize,
        height: usize,
        lines: Vec<String>,
        ink: Option<[u8; 3]>,
        bold: bool,
        italic: bool,
        dim: bool,
        /// Where its first line's middle is in the view, in CSS pixels.
        first: f64,
        /// The other row a single line's ink is on, when Chrome drew it
        /// across two rows.
        also: Option<usize>,
        /// The cells its ground is read from, when not its own: a
        /// control's cells on its row before its name (column, row,
        /// width), which hold its fill and none of the name's picture.
        around: Option<(usize, usize, usize)>,
        /// The rows just over and just under its own that hold an edge
        /// of its box: less than half of each, which rounding left out.
        edges: (Edge, Edge),
        /// A list item's marker, written before its first line.
        marker: String,
    }
    let (cw, ch) = (f64::from(CELL.0), f64::from(CELL.1));
    // A box's cells: its first column and row, its width and height, and
    // the row its middle is on.
    let placed = |rect: &Rect| -> Option<(usize, usize, usize, usize, usize, f64)> {
        let above = if pinned(page, rect) {
            page.scroll_y
        } else {
            top
        };
        let column = (rect.x / cw).round();
        // A line of text is placed by its middle, so one drawn across two
        // rows goes to the row that holds more of it.
        let first = ((rect.y - above) / ch).round();
        let last = ((rect.bottom() - above) / ch).round();
        let middle = ((rect.y + rect.height / 2.0 - above) / ch).floor();
        let width = ((rect.right() / cw).ceil() - column).max(1.0);
        if column >= cols as f64
            || rect.right() <= 0.0
            || last <= 0.0
            || first >= rows as f64
            || middle < 0.0
            || middle >= rows as f64
        {
            return None;
        }
        let row = first.max(0.0);
        let height = (last - row).max(1.0);
        Some((
            column.max(0.0) as usize,
            row as usize,
            width as usize,
            height as usize,
            middle as usize,
            rect.y - above,
        ))
    };
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Where the page's pinned bars are on screen: what scrolls under one
    // is not seen.
    let bars: Vec<(f64, f64)> = page
        .layers
        .iter()
        .filter(|layer| {
            matches!(
                layer.place,
                crate::model::Place::Pinned | crate::model::Place::Docked
            ) && layer.rect.width >= cols as f64 * cw / 2.0
        })
        .map(|layer| {
            (
                layer.rect.y - page.scroll_y,
                layer.rect.bottom() - page.scroll_y,
            )
        })
        .collect();
    let under_a_bar = |rect: &Rect| {
        let middle = rect.y + rect.height.min(ch) / 2.0 - top;
        !pinned(page, rect)
            && bars
                .iter()
                .any(|(from, to)| middle >= *from && middle < *to)
    };
    let mut boxes: Vec<Boxed> = Vec::new();
    // Where each box of text is in cells (column, row, width, height): a
    // box wraps as wide as the room beside it allows.
    let all_boxes = text_boxes(page);
    let places: Vec<(usize, usize, usize, usize)> = all_boxes
        .iter()
        .filter_map(|b| placed(&b.rect))
        .map(|(column, row, width, height, _, _)| (column, row, width, height))
        .collect();
    for text_box in all_boxes {
        let text = text_box.text();
        if text.trim().is_empty() || under_a_bar(&text_box.rect) {
            continue;
        }
        let Some((column, row, width, height, middle, y)) = placed(&text_box.rect) else {
            continue;
        };
        // Text the browser does not paint (hidden by its opacity, by a
        // clip, under what covers it) leaves no ink in the frame where
        // its box is: it is not written.
        if !has_ink(cells, (column, row), (width, height)) {
            continue;
        }
        let first = text_box.runs.iter().find(|r| !r.text.trim().is_empty());
        let single = height == 1 && !text.trim().contains('\n');
        let lines = if text_box.code {
            text.lines().map(str::to_string).collect()
        } else if single {
            // One line in Chrome is one line here: it runs on to the
            // right where there is room, and is cut where there is none.
            vec![one_line(&text)]
        } else {
            // The free cells to its right on its rows, short of the next
            // box by one.
            let beside = places
                .iter()
                .filter(|(c, r, _, h)| *c >= column + width && *r < row + height && r + h > row)
                .map(|(c, _, _, _)| c.saturating_sub(column + width + 1))
                .min()
                .unwrap_or(cols.saturating_sub(column + width));
            wrap_as_set(text.trim(), &text_box.rect, width, beside, cols - column)
        };
        let also = single
            .then(|| other_row(y, text_box.rect.height, middle, rows))
            .flatten();
        let own = if single { middle } else { row };
        let edges = edge_rows(y, text_box.rect.height, own, height, rows);
        boxes.push(Boxed {
            column,
            row: own,
            width,
            height,
            lines,
            ink: first.and_then(|r| r.color.as_deref()).and_then(css_rgb),
            bold: text_box.heading || first.is_some_and(|r| r.bold),
            italic: first.is_some_and(|r| r.italic),
            dim: false,
            first: if single {
                y + text_box.rect.height / 2.0
            } else {
                y + ch / 2.0
            },
            also,
            around: None,
            edges: (
                edges.0.filter(|(row, _)| Some(*row) != also),
                edges.1.filter(|(row, _)| Some(*row) != also),
            ),
            marker: text_box.marker.to_string(),
        });
    }
    // A button or a link whose words are not in any box (drawn by the
    // page as a picture, or by its style): its name, in the middle of it.
    let worded: std::collections::HashSet<usize> = text_boxes(page)
        .iter()
        .flat_map(|b| b.runs.iter().filter_map(|r| r.control))
        .collect();
    for (index, control) in page.controls.iter().enumerate() {
        let named = matches!(
            control.role,
            crate::model::Role::Button | crate::model::Role::Link | crate::model::Role::Tab
        ) && !control.icon_only
            && !control.hover_only
            && !control.name.trim().is_empty();
        if !named || worded.contains(&index) || control.rect.is_empty() {
            continue;
        }
        // One row of words only: a picture link's alt text stays unsaid.
        if control.rect.height > 3.0 * ch {
            continue;
        }
        let Some((column, _, width, _, middle, y)) = placed(&control.rect) else {
            continue;
        };
        let name = one_line(&control.name);
        let cells = cell_len(&name);
        if cells > width {
            continue;
        }
        // The frame's picture of the name: a line in the middle of the
        // control, no taller than the control is.
        let line = control.rect.height.min(1.4 * ch);
        let line_y = y + (control.rect.height - line) / 2.0;
        boxes.push(Boxed {
            column: column + (width - cells) / 2,
            row: middle,
            width: cells,
            height: 1,
            lines: vec![name],
            ink: None,
            bold: control.role == crate::model::Role::Button,
            italic: false,
            dim: false,
            first: y + control.rect.height / 2.0,
            also: None,
            around: ((width - cells) / 2 >= 1).then(|| (column, middle, (width - cells) / 2)),
            edges: edge_rows(line_y, line, middle, 1, rows),
            marker: String::new(),
        });
    }
    // A text field has no box: its value, or its name, where it is.
    for control in &page.controls {
        if !typed_into(control) || control.rect.is_empty() {
            continue;
        }
        let Some((column, _, width, _, middle, y)) = placed(&control.rect) else {
            continue;
        };
        let (text, dim) = match control.value.as_deref().filter(|v| !v.is_empty()) {
            Some(value) => (value.to_string(), false),
            None => (control.name.clone(), true),
        };
        if text.trim().is_empty() || width < 3 {
            continue;
        }
        // Inside the field's border, on its middle row.
        boxes.push(Boxed {
            column: column + 1,
            row: middle,
            width: width - 2,
            height: 1,
            lines: vec![crate::clean::truncate(&one_line(&text), width - 2)],
            ink: None,
            bold: false,
            italic: false,
            dim,
            first: y + control.rect.height / 2.0,
            also: None,
            around: None,
            edges: (None, None),
            marker: String::new(),
        });
    }
    // Which box claims each cell: a later one (nested deeper, painted
    // later) over an earlier one.
    const FREE: usize = usize::MAX;
    // A cell of a meter's or a progress bar's native bar: no text's.
    const BAR: usize = usize::MAX - 1;
    let mut claim = vec![vec![FREE; cols]; rows];
    for (index, b) in boxes.iter().enumerate() {
        for line in claim.iter_mut().skip(b.row).take(b.height) {
            for cell in line.iter_mut().skip(b.column).take(b.width) {
                *cell = index;
            }
        }
    }
    // The page's meters and progress bars, each as a bar of cells on the
    // row its middle is on: its label before it, its reading after.
    struct Bar {
        row: usize,
        /// The first cell written: the label's, or the bar's.
        from: usize,
        /// The first cell the frame's own picture of it is wiped from.
        wipe: usize,
        /// The rows its box is on.
        rows: (usize, usize),
        /// The first column of its box.
        origin: usize,
        label: String,
        lit: usize,
        len: usize,
        readout: String,
        colour: Option<&'static str>,
    }
    let mut bars_drawn: Vec<Bar> = Vec::new();
    for indicator in &page.indicators {
        // A drawing given a meter's role is the page's own picture of it,
        // and a rating its stars: the frame shows those.
        if indicator.media.is_some()
            || indicator.kind == crate::model::IndicatorKind::Rating
            || indicator.rect.is_empty()
            || under_a_bar(&indicator.rect)
        {
            continue;
        }
        let Some((column, _, width, _, middle, y)) = placed(&indicator.rect) else {
            continue;
        };
        let len = width.max(crate::indicator::MIN_BAR);
        if column + len > cols {
            continue;
        }
        // The rows its picture is on: its box's, and a row its edge is
        // within a pixel of the frame of (the frame is drawn small, so
        // an edge runs that far).
        let smear = 1.0 / CELLS_SCALE;
        let first_row = (((y - smear) / ch).floor().max(0.0) as usize).min(middle);
        let end_row = (((y + indicator.rect.height + smear) / ch).ceil().max(0.0) as usize)
            .clamp(middle + 1, rows);
        // Where its line of the page starts: the left edge of the
        // smallest block it is in.
        let left = page
            .blocks
            .iter()
            .filter(|block| {
                let (x, y) = (
                    indicator.rect.x + indicator.rect.width / 2.0,
                    indicator.rect.y + indicator.rect.height / 2.0,
                );
                // Its own box is no line of the page.
                block.rect.width > indicator.rect.width * 1.05
                    && x >= block.rect.x
                    && x < block.rect.right()
                    && y >= block.rect.y
                    && y < block.rect.bottom()
            })
            .min_by(|a, b| {
                (a.rect.width * a.rect.height)
                    .partial_cmp(&(b.rect.width * b.rect.height))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|block| block.rect.x)
            // In no block: where the page's text starts.
            .or_else(|| {
                page.blocks
                    .iter()
                    .filter(|block| !block.rect.is_empty())
                    .map(|block| block.rect.x)
                    .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            })
            .map_or(0, |x| ((x / cw).round().max(0.0) as usize).min(column));
        let origin = column;
        let free_before = claim[middle][..column]
            .iter()
            .rev()
            .take_while(|c| **c == FREE)
            .count();
        let label = if indicator.label_in_text {
            String::new()
        } else {
            one_line(&indicator.label)
        };
        // The label ends a cell before the bar, where Chrome has it, when
        // the cells there are no other text's.
        // A label wider in cells than the page drew it starts where the
        // line does, and the bar after it.
        let label_cells = cell_len(&label);
        let (from, label) = if label.is_empty() {
            (column, label)
        } else if column - free_before <= left && left + label_cells + 1 + len <= cols {
            (left.max(column.saturating_sub(label_cells + 1)), label)
        } else if free_before > label_cells {
            (column - label_cells - 1, label)
        } else {
            (column, String::new())
        };
        let column = if label.is_empty() {
            column
        } else {
            from + label_cells + 1
        };
        let lit = match indicator.share() {
            Some(share) => ((share.clamp(0.0, 1.0) * len as f64).round() as usize).min(len),
            None => (len / 4).max(1),
        };
        let room = cols - (column + len);
        let mut readout = format!(" {}", one_line(&indicator.readout()));
        if cell_len(&readout) > room {
            readout = cut_cells(&readout, room);
        }
        // The page's own label is somewhere before the bar: its picture
        // goes with it, as far as twice the label's length.
        let wipe = if label.is_empty() {
            column
        } else {
            column - free_before.min(2 * label_cells + 2)
        };
        let end = (column + len + cell_len(&readout)).min(cols);
        for cell in claim[middle].iter_mut().take(end).skip(wipe.min(from)) {
            *cell = BAR;
        }
        bars_drawn.push(Bar {
            row: middle,
            from,
            wipe: wipe.min(from),
            rows: (first_row, end_row),
            origin,
            label,
            lit,
            len,
            readout,
            // A meter's band, in the terminal's own colour of that name.
            // roles-guard: allow (a page's meter: content, not chrome)
            colour: Some(crate::indicator::colour(indicator))
                .filter(|name| matches!(*name, "green" | "yellow" | "red")),
        });
    }
    // The cells that hold a word's character, so two boxes side by side
    // keep a space between their words.
    let mut inked = vec![vec![false; cols]; rows];
    // The first row still free under what was written, by column: lines
    // closer together than a cell is tall would land on one row, so a
    // line of boxes starts under the words already above it, all its
    // boxes on one row as Chrome has them. No line is written over
    // another; a line pushed off the view shows after a scroll.
    let mut skyline = vec![0usize; cols];
    // Where a box that left rows of its own unused ends, by column: text
    // set larger than a cell (a figure two rows tall) is one row of
    // terminal text, and the line right under its box moves up to it, as
    // close as the page has them.
    let mut slack_end = vec![0usize; cols];
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|x, y| {
        boxes[*x]
            .first
            .partial_cmp(&boxes[*y].first)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    // The halves of cells that hold an edge of a box, by row and column:
    // the ground's colour for the upper half and for the lower.
    type Wiped = (Option<[u8; 3]>, Option<[u8; 3]>);
    let mut edge_wiped: std::collections::BTreeMap<(usize, usize), Wiped> =
        std::collections::BTreeMap::new();
    let mut out = Vec::new();
    let mut at = 0;
    while at < order.len() {
        // The boxes whose first lines Chrome drew on one line.
        let mut end = at + 1;
        while end < order.len() && boxes[order[end]].first - boxes[order[at]].first <= SAME_LINE {
            end += 1;
        }
        let together = &order[at..end];
        at = end;
        let push = together
            .iter()
            .map(|&i| {
                let b = &boxes[i];
                let under = skyline
                    .iter()
                    .skip(b.column)
                    .take(b.width.max(1))
                    .copied()
                    .max()
                    .unwrap_or(0);
                under.saturating_sub(b.row)
            })
            .max()
            .unwrap_or(0);
        // The rows the line may move up: each of its boxes starts where a
        // box with unused rows ends, and nothing is written in between.
        let lift = together
            .iter()
            .map(|&i| {
                let b = &boxes[i];
                if push > 0 || b.lines.len() != 1 {
                    return 0;
                }
                let across = b.column.min(cols)..(b.column + b.width.max(1)).min(cols);
                let ends = slack_end[across.clone()].iter().copied().max().unwrap_or(0);
                if ends == 0 || ends != b.row {
                    return 0;
                }
                let under = skyline[across].iter().copied().max().unwrap_or(0);
                b.row.saturating_sub(under)
            })
            .min()
            .unwrap_or(0);
        for &index in together {
            let b = &boxes[index];
            let span = b.width.min(cols.saturating_sub(b.column));
            let (from, size) = match b.around {
                Some((column, row, width)) => ((column, row), (width, 1)),
                None => ((b.column.saturating_sub(1), b.row), (span + 2, b.height)),
            };
            let ground = ground(cells, from, size, b.ink)
                .or_else(|| page.background.as_deref().and_then(css_rgb))
                .unwrap_or([255, 255, 255]);
            let mut fg = readable(b.ink, ground);
            if b.dim {
                // Between the text's colour and the ground: a placeholder.
                fg = [0, 1, 2].map(|c| ((u16::from(fg[c]) + u16::from(ground[c])) / 2) as u8);
            }
            // The frame's own picture of the text is not left around the
            // words: the cells of its box that are still its own are the
            // ground's colour.
            for (row, owners) in claim.iter().enumerate().skip(b.row).take(b.height) {
                // Each run of cells that are still this box's own.
                let mut start = None;
                let mine = owners
                    .iter()
                    .enumerate()
                    .skip(b.column)
                    .take(span)
                    .map(|(column, owner)| (column, *owner == index))
                    .chain(std::iter::once(((b.column + span).min(cols), false)));
                for (column, mine) in mine {
                    match (mine, start) {
                        (true, None) => start = Some(column),
                        (false, Some(from)) => {
                            out.push(TextRun {
                                row,
                                column: from,
                                text: " ".repeat(column - from),
                                fg,
                                bg: ground,
                                bold: false,
                                italic: false,
                                ink: None,
                            });
                            start = None;
                        }
                        _ => {}
                    }
                }
            }
            // A single line Chrome drew across two rows leaves its other
            // half on the row beside the one it is written on.
            if let Some(row) = b.also {
                let cells = b.lines.first().map_or(0, |l| cell_len(l));
                let width = span.min(2 * cells + 2);
                for column in b.column..(b.column + width).min(cols) {
                    edge_wiped.insert((row, column), (Some(ground), Some(ground)));
                }
            }
            // An edge of its box on the row over it or under it: that
            // half of the row is the ground's, and the other half stays
            // the frame's.
            for (edge, upper) in [(b.edges.0, false), (b.edges.1, true)] {
                let Some((row, whole)) = edge else { continue };
                for column in b.column..(b.column + span).min(cols) {
                    let wiped = edge_wiped.entry((row, column)).or_insert((None, None));
                    if upper || whole {
                        wiped.0 = Some(ground);
                    }
                    if !upper || whole {
                        wiped.1 = Some(ground);
                    }
                }
            }
            // The rows it may write: its own, then rows under it that no
            // other box claims, while it has lines left.
            let free = |claim: &[Vec<usize>], row: usize| {
                claim[row]
                    .iter()
                    .skip(b.column)
                    .take(span)
                    .all(|c| *c == FREE)
            };
            let first_row = b.row + push - lift;
            let mut row = first_row;
            let mut lines = b.lines.iter().peekable();
            while let Some(line) = lines.next() {
                if row >= rows {
                    break;
                }
                let own = row < first_row + b.height;
                if !own && !free(&claim, row) {
                    break;
                }
                // After another box's words, a space first: a box whose
                // place a longer neighbour took starts after it.
                let mut column = b.column;
                while column < cols
                    && (inked[row][column] || (column > 0 && inked[row][column - 1]))
                {
                    column += 1;
                }
                if column >= cols {
                    break;
                }
                // How far the line may run: its box, then free cells
                // after it, short of the next box by a cell.
                // A one-line box may also run over the box after it on
                // the same line, which then starts after it.
                let own_room = (b.column + span).saturating_sub(column);
                let mut room = own_room;
                let mut over_neighbour = false;
                while column + room < cols && !inked[row][column + room] {
                    let owner = claim[row][column + room];
                    let neighbour = b.height == 1
                        && owner != index
                        && together.contains(&owner)
                        && owner > index;
                    if owner != FREE && owner != index && !neighbour {
                        break;
                    }
                    over_neighbour |= neighbour;
                    room += 1;
                }
                if column + room < cols && room > own_room && !over_neighbour {
                    room -= 1;
                }
                // No row for the lines left: this one says so.
                let last_row =
                    row + 1 >= rows || (row + 1 >= first_row + b.height && !free(&claim, row + 1));
                let more = lines.peek().is_some() && last_row;
                let mut text = line.clone();
                if more {
                    text.push('…');
                }
                if cell_len(&text) > room {
                    text = cut_cells(&text, room);
                }
                // A list item's marker, before its first line, as
                // Chrome paints an outside marker: ending a space before
                // the item's words, on cells no other text has.
                let marker = cell_len(&b.marker);
                if row == first_row
                    && marker > 0
                    && !text.is_empty()
                    && column > marker
                    && (column - marker - 1..column)
                        .all(|at| !inked[row][at] && [FREE, index].contains(&claim[row][at]))
                {
                    let mut from = column - marker - 1;
                    // The frame's picture of it runs a cell further left
                    // (a bullet is drawn smaller than a cell): that cell
                    // is the ground's too, when no text has it.
                    let wipe = from > 0
                        && !inked[row][from - 1]
                        && [FREE, index].contains(&claim[row][from - 1]);
                    if wipe {
                        from -= 1;
                    }
                    for at in from..column {
                        claim[row][at] = index;
                        inked[row][at] = true;
                    }
                    out.push(TextRun {
                        row,
                        column: from,
                        text: format!("{}{} ", if wipe { " " } else { "" }, b.marker),
                        fg,
                        bg: ground,
                        bold: false,
                        italic: false,
                        ink: None,
                    });
                }
                if !text.is_empty() {
                    let cells = cell_len(&text);
                    for at in column..(column + cells).min(cols) {
                        claim[row][at] = index;
                        inked[row][at] = true;
                        skyline[at] = skyline[at].max(row + 1);
                    }
                    out.push(TextRun {
                        row,
                        column,
                        text,
                        fg,
                        bg: ground,
                        bold: b.bold,
                        italic: b.italic,
                        ink: None,
                    });
                }
                if more {
                    break;
                }
                row += 1;
            }
            // Rows of its box it did not write.
            let bottom = first_row + b.height;
            if row < bottom && lift == 0 {
                for end in slack_end.iter_mut().skip(b.column).take(span) {
                    *end = bottom;
                }
            }
        }
    }
    // The edges, where nothing was written and no box is: each half is
    // the ground of the box whose edge it holds, or stays the frame's.
    for ((row, column), (over, under)) in edge_wiped {
        if claim[row][column] != FREE {
            continue;
        }
        let Some(halves) = cells.get(row).and_then(|l| l.get(column)).and_then(halves) else {
            continue;
        };
        let (over, under) = (over.unwrap_or(halves.0), under.unwrap_or(halves.1));
        let flat = distance(over, under) <= INK;
        out.push(TextRun {
            row,
            column,
            text: if flat { " " } else { "▄" }.to_string(),
            fg: under,
            bg: over,
            bold: false,
            italic: false,
            ink: None,
        });
    }
    for bar in bars_drawn {
        let end = bar.from.max(bar.wipe) + cell_len(&bar.label) + 1 + bar.len;
        // The colour around it: the frame's on its row just after its
        // picture, or just before it, where the bar's own picture is not.
        let after = end + cell_len(&bar.readout) + 1;
        let beside = if after + 3 <= cols {
            (after, 3)
        } else if bar.wipe >= 2 {
            (bar.wipe - 2, 2)
        } else {
            (bar.wipe, (end - bar.wipe).min(cols - bar.wipe))
        };
        let ground = ground(cells, (beside.0, bar.row), (beside.1, 1), None)
            .or_else(|| page.background.as_deref().and_then(css_rgb))
            .unwrap_or([255, 255, 255]);
        let ink = readable(None, ground);
        let mix = |a: [u8; 3], b: [u8; 3], part: u16| {
            [0, 1, 2].map(|c| ((u16::from(a[c]) * part + u16::from(b[c]) * (4 - part)) / 4) as u8)
        };
        let mut named = |row: usize,
                         column: usize,
                         text: String,
                         fg: [u8; 3],
                         bold: bool,
                         ink: Option<&'static str>| {
            if !text.is_empty() && column < cols {
                out.push(TextRun {
                    row,
                    column,
                    text,
                    fg,
                    bg: ground,
                    bold,
                    italic: false,
                    ink,
                });
            }
        };

        // The frame's picture of the bar and of its label, wiped on every
        // row of its box where no text is.
        let bar_at = if bar.label.is_empty() {
            bar.from
        } else {
            bar.from + cell_len(&bar.label) + 1
        };
        let last = (bar_at + bar.len + cell_len(&bar.readout)).min(cols);
        for (row, owners) in claim.iter().enumerate().take(bar.rows.1).skip(bar.rows.0) {
            let mine = |column: usize| {
                row == bar.row || (owners[column] == FREE && column >= bar.origin.min(bar_at))
            };
            for (start, end) in stretches(bar.wipe, last, mine) {
                named(row, start, " ".repeat(end - start), ink, false, None);
            }
        }
        named(bar.row, bar.from, bar.label.clone(), ink, true, None);
        named(bar.row, bar_at, "━".repeat(bar.lit), ink, false, bar.colour);
        named(
            bar.row,
            bar_at + bar.lit,
            "━".repeat(bar.len - bar.lit),
            mix(ink, ground, 1),
            false,
            None,
        );
        named(
            bar.row,
            bar_at + bar.len,
            bar.readout.clone(),
            ink,
            false,
            None,
        );
    }
    out
}

/// The stretches of the columns `from..to` that `mine` accepts, each as
/// its first column and the one after its last.
fn stretches(from: usize, to: usize, mine: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for column in from..to {
        match (mine(column), start) {
            (true, None) => start = Some(column),
            (false, Some(first)) => {
                out.push((first, column));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(first) = start {
        out.push((first, to));
    }
    out
}

/// The other row the ink of a single line is on: a line whose box starts
/// `y` CSS pixels down the view and is `height` tall, written on row
/// `middle`. Its ink is the middle seven tenths of its box; a row that
/// holds two pixels of it or more is one it is on.
fn other_row(y: f64, height: f64, middle: usize, rows: usize) -> Option<usize> {
    let ch = f64::from(CELL.1);
    if height > 1.6 * ch {
        return None;
    }
    let (ink_top, ink_bottom) = (y + 0.15 * height, y + 0.85 * height);
    let (top, bottom) = (middle as f64 * ch, (middle + 1) as f64 * ch);
    if top - ink_top >= 2.0 && middle > 0 {
        Some(middle - 1)
    } else if ink_bottom - bottom >= 2.0 && middle + 1 < rows {
        Some(middle + 1)
    } else {
        None
    }
}

/// How close to a row's edge, in CSS pixels, a box may end and still
/// leave ink on the next row: a frame pixel covers several of the page's
/// and type's ink runs past its box, so ink that near the edge is on
/// both rows.
const EDGE: f64 = 4.0;

/// A row that holds an edge of a box, and whether the edge's ink is on
/// both its halves (`true`) or only on the half next to the box.
type Edge = Option<(usize, bool)>;

/// The rows just over and just under a box's own `height` rows from
/// `row` that hold an edge of it: a box `y` CSS pixels down the view and
/// `tall` high whose top or bottom is in a row that rounding left out,
/// or within [`EDGE`] of it. Its ink there (a descender, the top of a
/// capital) is in the half of the row next to the box, or in both.
fn edge_rows(y: f64, tall: f64, row: usize, height: usize, rows: usize) -> (Edge, Edge) {
    let ch = f64::from(CELL.1);
    let (top, bottom) = (row as f64 * ch, (row + height) as f64 * ch);
    // Past the middle of the row, or within a frame's pixel of it, its
    // ink is on both halves.
    let whole = |into: f64| into + EDGE > ch / 2.0;
    (
        (top - y > -EDGE && row > 0).then(|| (row - 1, whole(top - y))),
        (y + tall - bottom > -EDGE && row + height < rows)
            .then(|| (row + height, whole(y + tall - bottom))),
    )
}

/// The colours of a cell's upper and lower halves: each the colour its
/// character paints there, the cell's background, or between the two
/// where the half holds both. `None` for a character that is not a
/// block.
fn halves(cell: &ColorCell) -> Option<([u8; 3], [u8; 3])> {
    // The painted pixels of the upper and of the lower half, of two each.
    let (over, under) = match cell.glyph {
        ' ' => (0, 0),
        '▘' | '▝' => (1, 0),
        '▀' => (2, 0),
        '▖' | '▗' => (0, 1),
        '▌' | '▐' | '▞' | '▚' => (1, 1),
        '▛' | '▜' => (2, 1),
        '▄' => (0, 2),
        '▙' | '▟' => (1, 2),
        '█' => (2, 2),
        // A sextant: its top and bottom rows of pixels.
        c @ '\u{1FB00}'..='\u{1FB3B}' => {
            let mut mask = c as u32 - 0x1FB00 + 1;
            mask += u32::from(mask >= 21);
            mask += u32::from(mask >= 42);
            ((mask & 3).count_ones(), (mask >> 4 & 3).count_ones())
        }
        _ => return None,
    };
    let colour = |painted: u32| match painted {
        0 => cell.bg,
        2 => cell.fg,
        _ => [0, 1, 2].map(|c| ((u16::from(cell.fg[c]) + u16::from(cell.bg[c])) / 2) as u8),
    };
    Some((colour(over), colour(under)))
}

/// How different two colours of the frame are, squared, before the cells
/// of a box count as holding ink: about eleven of 255 a channel.
const INK: u32 = 400;

/// Whether the frame's cells from `(column, row)`, `(width, height)`
/// across and down, show anything but one flat colour: text painted
/// there leaves its ink in them, however small. Cells the frame does not
/// have (it is still coming) count as inked.
fn has_ink(
    cells: &[Vec<ColorCell>],
    (column, row): (usize, usize),
    (width, height): (usize, usize),
) -> bool {
    let mut first: Option<[u8; 3]> = None;
    let mut seen = false;
    for line in cells.iter().skip(row).take(height.max(1)) {
        for cell in line.iter().skip(column).take(width.max(1)) {
            seen = true;
            let ground = *first.get_or_insert(cell.bg);
            if distance(cell.fg, cell.bg) > INK
                || distance(cell.bg, ground) > INK
                || distance(cell.fg, ground) > INK
            {
                return true;
            }
        }
    }
    !seen
}

/// How many cells wide a box of `total` characters wraps: as many
/// characters a line as the browser set (type smaller than a cell has
/// more of them than the box has cells: a line then runs into the free
/// cells `beside` it), never fewer than its own `width`. A box the
/// view's edge cuts (`visible` cells of it show) keeps its lines, cut at
/// the edge, when less than half of each would show; else it wraps to
/// what shows.
fn wrap_width(rect: &Rect, total: usize, width: usize, beside: usize, visible: usize) -> usize {
    // Text that fills its box: its characters' area is the box's, a line
    // 2.4 characters tall (as [`word_box`] has it).
    let set = if total > 0 && rect.width > 0.0 && rect.height > 0.0 {
        let character = (rect.width * rect.height / (2.4 * total as f64)).sqrt();
        (rect.width / character).ceil() as usize
    } else {
        width
    };
    let wanted = set.clamp(width.max(1), (width + beside).max(1));
    if visible * 2 >= wanted {
        wanted.min(visible.max(1))
    } else {
        wanted
    }
}

/// How many lines the browser set a box of `total` characters in, by
/// the same estimate as [`wrap_width`]: at least one.
fn lines_set(rect: &Rect, total: usize) -> usize {
    if total == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return 1;
    }
    let character = (rect.width * rect.height / (2.4 * total as f64)).sqrt();
    ((rect.height / (2.4 * character)).round() as usize).max(1)
}

/// `text` wrapped for its box: [`wrap_width`] wide, then wider by a cell
/// at a time while that takes more lines than the browser set and there
/// are free cells `beside` it in view, so a comment of two lines in the
/// page is two lines here.
fn wrap_as_set(
    text: &str,
    rect: &Rect,
    width: usize,
    beside: usize,
    visible: usize,
) -> Vec<String> {
    let total = text.chars().count();
    let mut wide = wrap_width(rect, total, width, beside, visible);
    let most = (width + beside).min(visible);
    let set = lines_set(rect, total);
    let mut lines = wrap(text, wide);
    while lines.len() > set && wide < most {
        wide += 1;
        lines = wrap(text, wide);
    }
    lines
}

/// How far apart, in CSS pixels, the first lines of two boxes may be and
/// still be one line of the page.
const SAME_LINE: f64 = 4.0;

/// At most `width` cells of `text`, ending in `…` when cut.
fn cut_cells(text: &str, width: usize) -> String {
    if cell_len(text) <= width {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        if cell_len(&format!("{out}{c}")) + 1 > width {
            break;
        }
        out.push(c);
    }
    if width > 0 {
        out.push('…');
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

/// A row of block cells as segments, `width` cells of it: cells of the
/// same colours and character side by side are one segment.
fn cell_segments(line: &[ColorCell], width: usize) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut run: Option<(ColorCell, String)> = None;
    let flush = |run: &mut Option<(ColorCell, String)>, out: &mut Vec<Segment>| {
        if let Some((cell, text)) = run.take() {
            let style = Style::from_color(
                Some(rich::color::Color::from_rgb(
                    cell.fg[0], cell.fg[1], cell.fg[2],
                )),
                Some(rich::color::Color::from_rgb(
                    cell.bg[0], cell.bg[1], cell.bg[2],
                )),
            );
            out.push(Segment::new(text, Some(style)));
        }
    };
    for cell in line.iter().take(width) {
        match &mut run {
            Some((same, text)) if (same.fg, same.bg) == (cell.fg, cell.bg) => {
                text.push(cell.glyph);
            }
            _ => {
                flush(&mut run, &mut out);
                run = Some((*cell, cell.glyph.to_string()));
            }
        }
    }
    flush(&mut run, &mut out);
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
    if b.theatre.with(Option::is_some) {
        let keys = b
            .keymap
            .with(|k| crate::actions::keys_label(k, "media.theatre"));
        return format!(
            "[bold]theatre[/] | [muted]{} or Esc leaves[/]",
            crate::clean::markup(&keys)
        );
    }
    if b.page_keys.get() {
        let what = focus_name(b).unwrap_or_else(|| "the page".into());
        return format!(
            "[hint] page keys [/] {} has the keyboard · [muted]Esc gives it back[/]",
            crate::clean::markup(&crate::clean::truncate(&what, 60))
        );
    }
    let mut parts = vec!["pixels".to_string()];
    // With more than one tab, which is in front.
    let (at, tabs) = b.tabs.with(|t| (t.active() + 1, t.tabs().len()));
    if tabs > 1 {
        parts.push(format!("tab {at}/{tabs}"));
    }
    if let Some(focus) = focus_name(b) {
        parts.push(crate::clean::markup(&crate::clean::truncate(&focus, 60)));
    }
    parts.push(format!(
        "[muted]{} projection[/]",
        crate::clean::markup(&leave)
    ));
    parts.join(" | ")
}

/// The occurrence of `query` in the text `written` in cells (each a row,
/// a column and its words) nearest `label`, within two rows of it: its
/// row, its column and the word as written.
fn written_word(
    written: &[(usize, usize, String)],
    query: &str,
    label: &Label,
) -> Option<(usize, usize, String)> {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let mut best: Option<(usize, (usize, usize, String))> = None;
    for (row, column, text) in written {
        if row.abs_diff(label.row) > 2 {
            continue;
        }
        let lower = text.to_lowercase();
        if lower.len() != text.len() {
            continue;
        }
        let mut from = 0;
        while let Some(at) = lower[from..].find(&needle).map(|at| at + from) {
            from = at + needle.len();
            if !text.is_char_boundary(at) || !text.is_char_boundary(from) {
                break;
            }
            let at_column = column + cell_len(&text[..at]);
            let far = row.abs_diff(label.row) * 8 + at_column.abs_diff(label.column);
            if best.as_ref().is_none_or(|(least, _)| far < *least) {
                best = Some((far, (*row, at_column, text[at..from].to_string())));
            }
        }
    }
    best.map(|(_, word)| word)
}

/// What the element last used is, as the page has it now: a button the
/// page renamed since (`GO`, then `AGAIN`) is said by its new name. One
/// the page no longer has keeps the words it had.
fn focus_name(b: Browser) -> Option<String> {
    let (node, was) = b.pixel_focus.get()?;
    Some(
        b.page
            .with(|page| {
                page.as_ref()?
                    .controls
                    .iter()
                    .find(|control| control.node == node)
                    .map(crate::tab::describe)
            })
            .unwrap_or(was),
    )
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

/// Whether the user types into `control`: a text field, or a combo box
/// with no options of its own (an `<input>` with suggestions, as a search
/// box is; a `<select>` has options).
pub fn typed_into(control: &crate::model::Control) -> bool {
    control.role.is_text()
        || (control.role == crate::model::Role::ComboBox && control.options.is_empty())
}

/// A control of the page was used (a hint, a click): the status row says
/// which, and a text field takes the keyboard.
pub(crate) fn used(b: Browser, control: &crate::model::Control) {
    b.page_keys.set(typed_into(control));
    b.pixel_focus
        .set(Some((control.node, crate::tab::describe(control))));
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
        let (left, above) = b.screen_offset.get();
        let theatre = b.theatre.with(Option::is_some);
        let mut tiles: Vec<Tile> = b
            .screen_tiles
            .get()
            .into_iter()
            .map(|mut tile| {
                tile.col += left;
                tile.row += above;
                tile
            })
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
        // The page's text as written in cells: where find's word is.
        let mut written: Vec<(usize, usize, String)> = Vec::new();
        if pixels == Pixels::Cells {
            // Block characters from the frame, and the page's text over
            // them as text.
            let cells = b.screen_cells.get();
            let top = b.screen_at.get();
            let runs = b.page.with(|page| {
                page.as_ref()
                    .filter(|_| !cells.is_empty() && !theatre)
                    .map(|page| text_layer(page, &cells.read, top, width, height))
                    .unwrap_or_default()
            });
            for (row, line) in beside_text(&cells, &runs).iter().enumerate() {
                let Some(target) = rows.get_mut(row + above) else {
                    break;
                };
                if left > 0 {
                    target.push(Segment::new(" ".repeat(left), None));
                }
                target.extend(cell_segments(line, width.saturating_sub(left)));
                filled[row + above] = (left + line.len()).min(width);
            }
            for run in runs {
                written.push((run.row, run.column, run.text.clone()));
                let Some(row) = rows.get_mut(run.row) else {
                    continue;
                };
                let cells = cell_len(&run.text);
                if cells == 0 || run.column + cells > width {
                    continue;
                }
                let text_colour = run
                    .ink
                    .and_then(|name| rich::color::Color::parse(name).ok())
                    .unwrap_or_else(|| {
                        rich::color::Color::from_rgb(run.fg[0], run.fg[1], run.fg[2])
                    });
                let mut style = Style::from_color(
                    Some(text_colour),
                    Some(rich::color::Color::from_rgb(
                        run.bg[0], run.bg[1], run.bg[2],
                    )),
                );
                if (run.bold || run.italic)
                    && let Ok(more) = Style::parse(match (run.bold, run.italic) {
                        (true, true) => "bold italic",
                        (true, false) => "bold",
                        _ => "italic",
                    })
                {
                    style = style.combine(&more);
                }
                let mut next = columns(row, 0, run.column);
                next.push(Segment::new(run.text, Some(style)));
                next.extend(columns(row, run.column + cells, width));
                *row = next;
            }
        }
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
        let said = b.painted.get();
        let marks = Marks {
            hints: hints.as_ref(),
            find: find.as_deref().map(|q| (q, find_at)),
            found: Some(&said),
            selection: b.selection.get(),
        };
        let over = b.page.with(|page| {
            page.as_ref()
                .filter(|_| !theatre)
                .map(|page| labels(page, &marks, top, width, height))
                .unwrap_or_default()
        });
        for mut label in over {
            // In cells the text is written where the terminal's cells
            // put it, not where Chrome's pixels had it: find's word is
            // marked where it is written.
            if label.style == FOUND
                && let Some(query) = find.as_deref()
                && let Some((row, column, word)) = written_word(&written, query, &label)
            {
                (label.row, label.column, label.text) = (row, column, word);
            }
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
            // (A theme style by its name; a definition still parses.)
            let style = console
                .get_style(&rich::style::StyleType::Name(label.style.to_string()))
                .ok();
            next.push(Segment::new(text, style));
            next.extend(columns(row, label.column + cells, width));
            *row = next;
        }
        rows
    })
    .on_mouse(move |cx, mouse| {
        // In theatre mode the view is the video, not the page: a click
        // plays or pauses it.
        if b.theatre.with_untracked(Option::is_some) {
            if mouse.kind == MouseKind::Down(Button::Left) {
                crate::app::run(b, "media.play_pause", cx);
            }
            return true;
        }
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
            glyphs: CellGlyphs::Quadrants,
            encoding: None,
        }
    }

    #[test]
    fn a_word_in_a_box_is_placed_by_its_line_and_its_place_in_it() {
        // One line, 18 pixels tall: characters 7.5 pixels wide.
        let line = Rect::new(100.0, 40.0, 600.0, 18.0);
        let word = word_box(&line, 40, 10, 5);
        assert_eq!((word.x, word.y, word.height), (175.0, 40.0, 18.0));
        assert_eq!(word.width, 37.5);
        // Four lines of 50 characters fill a 400 by 80 box: the 120th
        // character is the 20th of the third line.
        let block = Rect::new(0.0, 0.0, 400.0, 80.0);
        let word = word_box(&block, 200, 120, 4);
        assert_eq!((word.x, word.y, word.height), (160.0, 40.0, 20.0));
        // Nothing to place it by: the box itself.
        assert_eq!(word_box(&block, 0, 0, 0), block);
    }

    #[test]
    fn where_the_browser_said_the_words_are_wins_over_the_estimate() {
        let page = Page::default();
        let said = (
            "glow".to_string(),
            vec![
                (Rect::new(300.0, 90.0, 30.0, 18.0), "Glow".to_string()),
                (Rect::new(10.0, 20.0, 30.0, 18.0), "glow".to_string()),
            ],
        );
        // In reading order, and only for the text it was asked for.
        let found = places(&page, "glow", &said);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1, "glow");
        assert_eq!(found[1].0.x, 300.0);
        assert!(places(&page, "bloom", &said).is_empty());
    }

    #[test]
    fn a_match_the_browser_did_not_give_is_kept_from_the_model() {
        // Two paragraphs that read "hello world"; the first is split by
        // markup, and the browser's answer has only the second.
        let block = |y: f64, runs: &[&str]| crate::model::Block {
            kind: crate::model::BlockKind::Paragraph,
            runs: runs
                .iter()
                .map(|text| crate::model::Run {
                    text: (*text).to_string(),
                    ..Default::default()
                })
                .collect(),
            quote: 0,
            rect: Rect::new(24.0, y, 200.0, 24.0),
            frame: Rect::new(24.0, y, 600.0, 24.0),
            node: 1,
            region: None,
            stack: Default::default(),
        };
        let page = Page {
            blocks: vec![
                block(24.0, &["hello ", "world"]),
                block(64.0, &["hello world"]),
            ],
            ..Default::default()
        };
        let said = (
            "hello world".to_string(),
            vec![(Rect::new(24.0, 66.0, 80.0, 18.0), "hello world".to_string())],
        );
        let found = places(&page, "hello world", &said);
        assert_eq!(found.len(), 2, "{found:?}");
        // The model's for the first paragraph, the browser's for the second.
        assert!(found[0].0.y < 60.0);
        assert_eq!(found[1].0, said.1[0].0);
        // A block the browser answered for is not doubled.
        let both = (
            said.0.clone(),
            vec![
                (Rect::new(24.0, 26.0, 80.0, 18.0), "hello world".to_string()),
                said.1[0].clone(),
            ],
        );
        assert_eq!(places(&page, "hello world", &both).len(), 2);
    }

    #[test]
    fn in_cells_a_found_word_is_marked_where_it_is_written() {
        let written = vec![
            (4, 2, "Every wave left a line of light.".to_string()),
            (6, 2, "The light lasts a week.".to_string()),
            (20, 0, "light".to_string()),
        ];
        let label = |row: usize, column: usize| Label {
            row,
            column,
            text: "light".into(),
            style: FOUND,
        };
        // The nearest occurrence, as written.
        assert_eq!(
            written_word(&written, "LIGHT", &label(4, 20)),
            Some((4, 28, "light".to_string()))
        );
        assert_eq!(
            written_word(&written, "light", &label(5, 3)),
            Some((6, 6, "light".to_string()))
        );
        // None within two rows: the label stays where it was.
        assert_eq!(written_word(&written, "light", &label(12, 0)), None);
        assert_eq!(written_word(&written, "", &label(4, 0)), None);
    }

    #[test]
    fn an_edge_of_a_box_is_on_the_row_rounding_left_out() {
        let ch = f64::from(CELL.1);
        // Rows 2 and 3 from five pixels in, and three pixels into row 4:
        // on its upper half.
        assert_eq!(
            edge_rows(2.0 * ch + 5.0, 2.0 * ch - 2.0, 2, 2, 10),
            (None, Some((4, false)))
        );
        // Seven pixels of row 1 over it, which a frame's pixel takes past
        // the row's middle; it ends five short of row 3.
        assert_eq!(
            edge_rows(2.0 * ch - 7.0, ch + 2.0, 2, 1, 10),
            (Some((1, true)), None)
        );
        // It ends on the rows' edges: its ink is on the rows next to it.
        assert_eq!(
            edge_rows(2.0 * ch, ch, 2, 1, 10),
            (Some((1, false)), Some((3, false)))
        );
        // Well inside its row: no edge. No row past the view.
        assert_eq!(edge_rows(2.0 * ch + 5.0, ch - 10.0, 2, 1, 10), (None, None));
        assert_eq!(
            edge_rows(9.0 * ch, ch + 5.0, 9, 1, 10),
            (Some((8, false)), None)
        );
    }

    #[test]
    fn a_cells_halves_are_what_its_character_paints_there() {
        let cell = |glyph| ColorCell {
            glyph,
            fg: [200, 0, 0],
            bg: [0, 0, 100],
        };
        assert_eq!(halves(&cell('▀')), Some(([200, 0, 0], [0, 0, 100])));
        assert_eq!(halves(&cell('▄')), Some(([0, 0, 100], [200, 0, 0])));
        assert_eq!(halves(&cell('▙')), Some(([100, 0, 50], [200, 0, 0])));
        assert_eq!(halves(&cell(' ')), Some(([0, 0, 100], [0, 0, 100])));
        // The sextant with only its top left pixel, and the one with all
        // but its top left.
        assert_eq!(
            halves(&cell('\u{1FB00}')),
            Some(([100, 0, 50], [0, 0, 100]))
        );
        assert_eq!(
            halves(&cell('\u{1FB3B}')),
            Some(([100, 0, 50], [200, 0, 0]))
        );
        assert_eq!(halves(&cell('a')), None);
    }

    #[test]
    fn a_box_takes_the_lines_the_browser_set_where_there_is_room() {
        // Two lines of small type, the second the longer: 33 and 39
        // characters in a box 240 pixels wide (30 cells).
        let text = "pg on Oct 9, 2006 | parent [-] Is there anywhere to eat on Sandhill Road?";
        let rect = Rect::new(40.0, 100.0, 240.0, 34.0);
        assert_eq!(lines_set(&rect, text.chars().count()), 2);
        let lines = wrap_as_set(text, &rect, 30, 40, 70);
        assert_eq!(lines.len(), 2, "{lines:?}");
        // With no room beside it, it wraps to its box.
        assert!(wrap_as_set(text, &rect, 30, 0, 70).len() > 2);
    }

    #[test]
    fn a_box_with_one_flat_colour_in_the_frame_has_no_ink() {
        let cell = |fg: [u8; 3], bg: [u8; 3]| ColorCell {
            glyph: '▘', fg, bg
        };
        let flat = vec![vec![cell([0, 0, 0], [0, 0, 0]); 10]; 4];
        assert!(!has_ink(&flat, (2, 1), (5, 2)));
        // Faint type is ink: a few steps of grey in one cell.
        let mut faint = flat.clone();
        faint[2][4] = cell([30, 30, 30], [0, 0, 0]);
        assert!(has_ink(&faint, (2, 1), (5, 2)));
        assert!(!has_ink(&faint, (6, 0), (3, 1)), "not in that box");
        // Two flat colours side by side are something painted too.
        let mut edge = flat.clone();
        edge[1][3] = cell([200, 200, 200], [200, 200, 200]);
        assert!(has_ink(&edge, (2, 1), (5, 2)));
        // The frame has not come that far yet: not hidden, just unseen.
        assert!(has_ink(&flat, (0, 9), (4, 1)));
    }

    #[test]
    fn a_box_wraps_as_wide_as_the_browser_set_it() {
        // 300 characters of small type in 300 x 60 pixels (37 cells):
        // about 60 to a line. With room beside it, it wraps there.
        let small = Rect::new(0.0, 0.0, 300.0, 60.0);
        assert_eq!(wrap_width(&small, 300, 37, 40, 80), 60);
        // No room beside it: its own width.
        assert_eq!(wrap_width(&small, 300, 37, 0, 80), 37);
        // Type as large as a cell or larger: its own width, never less.
        let large = Rect::new(0.0, 0.0, 320.0, 72.0);
        assert_eq!(wrap_width(&large, 60, 40, 30, 80), 40);
        // Cut by the view's edge with most of it showing: what shows.
        assert_eq!(wrap_width(&large, 60, 40, 0, 30), 30);
        // Only a sliver shows: its lines are kept and cut, not wrapped
        // one word to a line.
        assert_eq!(wrap_width(&large, 60, 40, 0, 3), 40);
    }

    #[test]
    fn the_cells_beside_written_text_are_averaged_not_marked() {
        // A word's own picture runs past its box: beside a written run the
        // cell is the averaged one (a tint), elsewhere the marked one.
        let cell = |glyph, fg| ColorCell {
            glyph,
            fg,
            bg: [255; 3],
        };
        let cells = Cells {
            shown: vec![vec![cell('▌', [0; 3]); 8]],
            read: vec![vec![cell('▌', [200; 3]); 8]],
        };
        let run = TextRun {
            row: 0,
            column: 2,
            text: "ab".into(),
            fg: [0; 3],
            bg: [255; 3],
            bold: false,
            italic: false,
            ink: None,
        };
        let drawn = beside_text(&cells, &[run]);
        let fg: Vec<u8> = drawn[0].iter().map(|c| c.fg[0]).collect();
        assert_eq!(fg, [0, 200, 0, 0, 200, 0, 0, 0]);
    }

    #[test]
    fn frames_for_block_characters_are_half_the_size() {
        assert_eq!(frame_scale(Pixels::Cells), CELLS_SCALE);
        assert_eq!(frame_scale(Pixels::Kitty), 1.0);
        assert_eq!(frame_scale(Pixels::Sixel), 1.0);
        // In cells a frame is block cells, every one drawn again.
        let mut screen = Screen::new();
        let budget = ByteBudget::new(64 << 20);
        let frame = Raster::from_fn(16, 18, |x, _| if x < 8 { [0, 0, 0, 255] } else { [255; 4] });
        let cells = Cut {
            pixels: Pixels::Cells,
            ..cut(8, 4, 0.0)
        };
        assert_eq!(
            screen.take(&frame, cells, &budget, Instant::now()),
            Some(32)
        );
        assert!(screen.tiles().is_empty());
        let shown = &screen.cells.shown;
        assert_eq!((shown.len(), shown[0].len()), (4, 8));
        assert_eq!(shown[0][0].bg, [0, 0, 0]);
        assert_eq!(shown[0][7].bg, [255, 255, 255]);
        assert_eq!(screen.cells.read, *shown);
        // Side by side cells of one colour are one segment.
        assert_eq!(cell_segments(&shown[0], 8).len(), 2);
    }

    #[test]
    fn a_video_keeps_its_shape_in_theatre_mode() {
        // 16:9 in 120 x 36 cells of 8 x 18: the full width, 30 rows, in
        // the middle.
        assert_eq!(fitted(640.0, 360.0, 120, 36), (120, 30, 0, 3));
        // A tall video: the full height, in the middle.
        assert_eq!(fitted(360.0, 640.0, 120, 36), (46, 36, 37, 0));
        assert_eq!(fitted(0.0, 0.0, 80, 20), (80, 20, 0, 0));
    }

    #[test]
    fn text_is_cut_to_cells_and_colours_are_read() {
        assert_eq!(cut_cells("abcdef", 4), "abc…");
        assert_eq!(cut_cells("abc", 4), "abc");
        assert_eq!(css_rgb("rgb(255, 102, 0)"), Some([255, 102, 0]));
        assert_eq!(css_rgb("rgba(0, 0, 0, 0)"), None);
        // The page's colour where it can be read; else black or white.
        assert_eq!(readable(Some([255, 102, 0]), [20, 20, 20]), [255, 102, 0]);
        assert_eq!(
            readable(Some([200, 200, 200]), [255, 255, 255]),
            [20, 20, 20]
        );
        assert_eq!(readable(None, [10, 20, 60]), [240, 240, 240]);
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
