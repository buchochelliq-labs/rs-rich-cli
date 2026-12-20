//! A whole frame as tiles (#818): each frame (a browser's screencast, an
//! emulator's screen) is fitted to the cells it is drawn in and cut into
//! tiles a few cells a side, each a [`Picture`] of its own. A tile whose
//! pixels did not change keeps its picture, id and version, so a painter
//! that sends a picture once per version (intuiTUIve's `image_graphics`,
//! Kitty's placeholders) sends the terminal only the tiles that changed.
//!
//! What it saves depends on what moves: a caret blinking or a spinner
//! turning changes one tile of hundreds; a page scrolling moves every row,
//! so nearly every tile changes and it costs about what a whole frame
//! does. Behind the `frames` feature.
//!
//! ```
//! use rich_art::Raster;
//! use rich_art::tiles::Tiler;
//!
//! // 16 x 8 cells in tiles of 8 x 4 cells: four tiles.
//! let mut tiler = Tiler::new(8, 4);
//! let frame = Raster::filled(160, 80, [255, 255, 255, 255]);
//! assert_eq!(tiler.update(&frame, 16, 8).len(), 4);
//! // The same frame again: nothing changed.
//! assert!(tiler.update(&frame, 16, 8).is_empty());
//! // One pixel in the bottom right changes one tile.
//! let changed = Raster::from_fn(160, 80, |x, y| {
//!     if (x, y) == (150, 70) { [0, 0, 0, 255] } else { [255, 255, 255, 255] }
//! });
//! assert_eq!(tiler.update(&changed, 16, 8), [3]);
//! ```

use std::hash::{Hash, Hasher};

use image::{RgbaImage, imageops::FilterType};

use crate::graphics::CellPixels;
use crate::picture::{Pacer, Picture, Pixels};

/// The tile size the issue proposes, in cells of [`CellPixels::DEFAULT`]:
/// 8 x 4 cells, 64 x 64 pixels.
pub const TILE_CELLS: (usize, usize) = (8, 4);

/// One tile: where it is, in cells, and its picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    /// Its first column in the frame's cells.
    pub col: usize,
    /// Its first row in the frame's cells.
    pub row: usize,
    /// Its size in cells (the last column and row of tiles may be
    /// smaller).
    pub cols: usize,
    /// Its height in cells (see [`Tile::cols`]).
    pub rows: usize,
    /// Its pixels, fitted to its cells: a new version when they change.
    pub picture: Picture,
    hash: u64,
}

/// Cuts frames into [`Tile`]s and tells which changed.
#[derive(Clone, Debug)]
pub struct Tiler {
    tile_cols: usize,
    tile_rows: usize,
    /// The frame's size in cells, as last updated.
    cols: usize,
    rows: usize,
    tiles: Vec<Tile>,
}

impl Default for Tiler {
    fn default() -> Tiler {
        Tiler::new(TILE_CELLS.0, TILE_CELLS.1)
    }
}

impl Tiler {
    /// Tiles of `tile_cols` x `tile_rows` cells (each at least 1).
    pub fn new(tile_cols: usize, tile_rows: usize) -> Tiler {
        Tiler {
            tile_cols: tile_cols.max(1),
            tile_rows: tile_rows.max(1),
            cols: 0,
            rows: 0,
            tiles: Vec::new(),
        }
    }

    /// The tiles, row by row.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// The frame's size in cells, as last updated.
    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Take `frame`, drawn in `cols` x `rows` cells: it is stretched to
    /// those cells (at [`CellPixels::DEFAULT`]) and cut into tiles. The
    /// indices of the tiles that changed, in order: all of them when the
    /// size in cells changed.
    pub fn update(&mut self, frame: &crate::Raster, cols: usize, rows: usize) -> Vec<usize> {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let cell = CellPixels::DEFAULT;
        let (width, height) = cell.span(cols, rows);
        let rgba;
        let fitted;
        let frame = if frame.dimensions() == (width, height) {
            rgba = frame.rgba8();
            &*rgba
        } else {
            fitted = frame
                .dynamic()
                .resize_exact(width, height, FilterType::Triangle)
                .to_rgba8();
            &fitted
        };
        let resized = (cols, rows) != (self.cols, self.rows);
        if resized {
            self.tiles.clear();
            self.cols = cols;
            self.rows = rows;
        }
        let mut changed = Vec::new();
        let mut index = 0;
        for row in (0..rows).step_by(self.tile_rows) {
            for col in (0..cols).step_by(self.tile_cols) {
                let (tile_cols, tile_rows) = (
                    self.tile_cols.min(cols - col),
                    self.tile_rows.min(rows - row),
                );
                let (x, y) = (col as u32 * cell.width(), row as u32 * cell.height());
                let (w, h) = cell.span(tile_cols, tile_rows);
                let pixels = image::imageops::crop_imm(frame, x, y, w, h).to_image();
                let hash = hash_of(&pixels);
                match self.tiles.get_mut(index) {
                    Some(tile) if tile.hash == hash => {}
                    Some(tile) => {
                        if let Some(next) = tile.picture.next_rgba(w, h, pixels.into_raw()) {
                            tile.picture = next;
                            tile.hash = hash;
                            changed.push(index);
                        }
                    }
                    None => {
                        if let Some(picture) = Picture::from_rgba(w, h, pixels.into_raw()) {
                            self.tiles.push(Tile {
                                col,
                                row,
                                cols: tile_cols,
                                rows: tile_rows,
                                picture,
                                hash,
                            });
                            changed.push(index);
                        }
                    }
                }
                index += 1;
            }
        }
        changed
    }

    /// What sending the tiles `changed` is likely to cost through
    /// `pixels`, before anything is measured ([`Pacer::estimate`]): what
    /// a byte budget weighs before it lets a frame through.
    pub fn estimate(&self, changed: &[usize], pixels: Pixels) -> u64 {
        changed
            .iter()
            .filter_map(|&i| self.tiles.get(i))
            .map(|tile| Pacer::estimate(pixels, tile.cols, tile.rows))
            .sum()
    }

    /// The escapes that send the tiles `changed` through `pixels`, each
    /// drawn in its own cells (Kitty's upload for its placeholders): what
    /// a painter writes for them, for measuring.
    pub fn encode(&self, changed: &[usize], pixels: Pixels) -> Vec<String> {
        changed
            .iter()
            .filter_map(|&i| self.tiles.get(i))
            .filter_map(|tile| tile.picture.encode(pixels, tile.cols, tile.rows))
            .collect()
    }
}

/// Frames of a scrolled document as tiles kept by document row: a view
/// that scrolls by whole cell rows keeps every row that is still in view
/// (its picture, id and version), so a painter that sends a picture once
/// per version sends the terminal only the rows that came into view, not
/// the whole frame as [`Tiler`] would.
///
/// Each tile is one cell row high and `tile_cols` cells wide, and is cut
/// at exactly `cell`'s pixels, so a terminal that draws a tile in its
/// cells does not rescale it and the rows meet without a seam. A frame
/// taken between two rows (`phase`: how many pixels of its first row are
/// scrolled off) shares nothing with rows cut at another phase: a change
/// of phase starts again, as a new size in cells or a new cell size does.
///
/// ```
/// use rich_art::Raster;
/// use rich_art::graphics::CellPixels;
/// use rich_art::tiles::ScrollTiler;
///
/// let cell = CellPixels::DEFAULT;
/// // A document of rows, each its own grey; a view of 8 x 4 cells.
/// let view = |top: u32| Raster::from_fn(64, 64, move |_, y| {
///     let row = (top + y / 16) as u8;
///     [row * 20, row * 20, row * 20, 255]
/// });
/// let mut tiler = ScrollTiler::new(8);
/// assert_eq!(tiler.update(&view(0), 8, 4, cell, 0, 0).len(), 4);
/// // One row down: three rows stay, one is new.
/// assert_eq!(tiler.update(&view(1), 8, 4, cell, 1, 0), [3]);
/// // And back: the row that left is still kept.
/// assert!(tiler.update(&view(0), 8, 4, cell, 0, 0).is_empty());
/// ```
#[derive(Clone, Debug)]
pub struct ScrollTiler {
    tile_cols: usize,
    /// What the kept rows were cut for: cells across, cell size, phase.
    cut: (usize, CellPixels, u32),
    /// Each kept tile, by document row and first column.
    kept: std::collections::HashMap<(i64, usize), (u64, Picture)>,
    /// The view's tiles, as last updated.
    tiles: Vec<Tile>,
}

impl ScrollTiler {
    /// Tiles of `tile_cols` cells across (at least 1) and one row high.
    pub fn new(tile_cols: usize) -> ScrollTiler {
        ScrollTiler {
            tile_cols: tile_cols.max(1),
            cut: (0, CellPixels::DEFAULT, 0),
            kept: std::collections::HashMap::new(),
            tiles: Vec::new(),
        }
    }

    /// The view's tiles, row by row, as last updated.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// Forget every row: the next frame is cut whole.
    pub fn clear(&mut self) {
        self.kept.clear();
        self.tiles.clear();
    }

    /// Take `frame`, a view of `cols` x `rows` cells of `cell` pixels whose
    /// first row is the document's row `top`, `phase` pixels of it
    /// scrolled off: it is stretched to those cells and cut into tiles.
    /// The indices (into [`tiles`](Self::tiles)) of the tiles that are new
    /// or changed, in order. Rows more than a view away from this one are
    /// forgotten.
    ///
    /// A tile is told apart by the frame's own pixels under it (and the
    /// one pixel around them that stretching it reads), not by the
    /// stretched ones: so a row keeps its tile wherever the view shows it,
    /// and only a tile that changed is stretched.
    pub fn update(
        &mut self,
        frame: &crate::Raster,
        cols: usize,
        rows: usize,
        cell: CellPixels,
        top: i64,
        phase: u32,
    ) -> Vec<usize> {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let (width, height) = cell.span(cols, rows);
        let source = frame.rgba8();
        let source = &*source;
        if source.width() == 0 || source.height() == 0 {
            self.tiles.clear();
            return Vec::new();
        }
        if self.cut != (cols, cell, phase) {
            self.kept.clear();
            self.cut = (cols, cell, phase);
        }
        let near = rows as i64;
        self.kept
            .retain(|(row, _), _| *row >= top - near && *row < top + 2 * near);
        self.tiles.clear();
        let stretch = Stretch::new(source.dimensions(), (width, height));
        let mut changed = Vec::new();
        for row in 0..rows {
            for col in (0..cols).step_by(self.tile_cols) {
                let tile_cols = self.tile_cols.min(cols - col);
                let (x, y) = (col as u32 * cell.width(), row as u32 * cell.height());
                let (w, h) = cell.span(tile_cols, 1);
                let hash = stretch.hash(source, x, y, w, h);
                let key = (top + row as i64, col);
                let picture = match self.kept.get(&key) {
                    Some((kept, picture)) if *kept == hash => Some(picture.clone()),
                    Some((_, picture)) => {
                        changed.push(self.tiles.len());
                        picture.next_rgba(w, h, stretch.cut(source, x, y, w, h))
                    }
                    None => {
                        changed.push(self.tiles.len());
                        Picture::from_rgba(w, h, stretch.cut(source, x, y, w, h))
                    }
                };
                let Some(picture) = picture else {
                    changed.pop();
                    continue;
                };
                self.kept.insert(key, (hash, picture.clone()));
                self.tiles.push(Tile {
                    col,
                    row,
                    cols: tile_cols,
                    rows: 1,
                    picture,
                    hash,
                });
            }
        }
        changed
    }

    /// What sending the tiles `changed` is likely to cost through
    /// `pixels` at `cell` pixels a cell ([`Pacer::estimate_with_metrics`]).
    pub fn estimate(&self, changed: &[usize], pixels: Pixels, cell: CellPixels) -> u64 {
        changed
            .iter()
            .filter_map(|&i| self.tiles.get(i))
            .map(|tile| Pacer::estimate_with_metrics(pixels, tile.cols, tile.rows, cell))
            .sum()
    }
}

/// A frame stretched to another size, a part at a time: each pixel of
/// the result is read from the frame at the same place whichever part it
/// is cut with (bilinear, in fixed point), so parts cut apart meet as the
/// whole would, and a part's pixels depend only on the frame's pixels
/// under it and one pixel around them.
struct Stretch {
    /// The frame's size.
    from: (u32, u32),
    /// Frame pixels per result pixel, in 1/65536ths.
    step: (u64, u64),
    /// Whether the result is the frame, pixel for pixel.
    same: bool,
}

impl Stretch {
    fn new(from: (u32, u32), to: (u32, u32)) -> Stretch {
        Stretch {
            from,
            step: (
                (u64::from(from.0) << 16) / u64::from(to.0.max(1)),
                (u64::from(from.1) << 16) / u64::from(to.1.max(1)),
            ),
            same: from == to,
        }
    }

    /// Where the result's pixel `at` reads the frame along an axis of
    /// `size` pixels stepped by `step`: the pixel before, the pixel
    /// after, and the weight of the second in 1/256ths.
    fn tap(at: u32, step: u64, size: u32) -> (u32, u32, u32) {
        // The centre of the result's pixel, in the frame, less half a
        // pixel: in 1/65536ths, never below zero.
        let centre = (((u64::from(at) << 16) + (1 << 15)) * step) >> 16;
        let place = centre.saturating_sub(1 << 15);
        let first = ((place >> 16) as u32).min(size - 1);
        let second = (first + 1).min(size - 1);
        (first, second, ((place & 0xffff) >> 8) as u32)
    }

    /// The frame's rows and columns the result's rectangle reads.
    fn reads(&self, x: u32, y: u32, w: u32, h: u32) -> (u32, u32, u32, u32) {
        if self.same {
            return (x, y, (x + w).min(self.from.0), (y + h).min(self.from.1));
        }
        let (x0, _, _) = Self::tap(x, self.step.0, self.from.0);
        let (_, x1, _) = Self::tap(x + w.max(1) - 1, self.step.0, self.from.0);
        let (y0, _, _) = Self::tap(y, self.step.1, self.from.1);
        let (_, y1, _) = Self::tap(y + h.max(1) - 1, self.step.1, self.from.1);
        (x0, y0, x1 + 1, y1 + 1)
    }

    /// A hash of the frame's pixels the result's rectangle reads.
    fn hash(&self, frame: &RgbaImage, x: u32, y: u32, w: u32, h: u32) -> u64 {
        let (x0, y0, x1, y1) = self.reads(x, y, w, h);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (x1.saturating_sub(x0), y1.saturating_sub(y0), w, h).hash(&mut hasher);
        let raw = frame.as_raw();
        let stride = frame.width() as usize * 4;
        for row in y0..y1 {
            let start = row as usize * stride + x0 as usize * 4;
            let end = row as usize * stride + x1 as usize * 4;
            if let Some(pixels) = raw.get(start..end) {
                pixels.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// The result's rectangle, as RGBA bytes.
    fn cut(&self, frame: &RgbaImage, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
        let raw = frame.as_raw();
        let stride = frame.width() as usize * 4;
        let mut out = Vec::with_capacity(w as usize * h as usize * 4);
        if self.same {
            for row in y..y + h {
                let start = row as usize * stride + x as usize * 4;
                match raw.get(start..start + w as usize * 4) {
                    Some(pixels) => out.extend_from_slice(pixels),
                    None => out.resize(out.len() + w as usize * 4, 0),
                }
            }
            return out;
        }
        let across: Vec<(u32, u32, u32)> = (x..x + w)
            .map(|at| Self::tap(at, self.step.0, self.from.0))
            .collect();
        for at in y..y + h {
            let (y0, y1, wy) = Self::tap(at, self.step.1, self.from.1);
            let (above, below) = (y0 as usize * stride, y1 as usize * stride);
            for &(x0, x1, wx) in &across {
                let (left, right) = (x0 as usize * 4, x1 as usize * 4);
                for channel in 0..4 {
                    let a = u32::from(raw[above + left + channel]);
                    let b = u32::from(raw[above + right + channel]);
                    let c = u32::from(raw[below + left + channel]);
                    let d = u32::from(raw[below + right + channel]);
                    let upper = a * (256 - wx) + b * wx;
                    let lower = c * (256 - wx) + d * wx;
                    out.push(((upper * (256 - wy) + lower * wy + (1 << 15)) >> 16) as u8);
                }
            }
        }
        out
    }
}

/// A hash of a tile's pixels.
fn hash_of(pixels: &RgbaImage) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    pixels.dimensions().hash(&mut hasher);
    pixels.as_raw().hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn white(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_pixel(width, height, Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn a_frame_is_cut_into_tiles_and_the_edges_are_smaller() {
        let mut tiler = Tiler::new(8, 4);
        // 20 x 10 cells: three columns of tiles (8, 8, 4) and three rows
        // (4, 4, 2).
        let changed = tiler.update(&crate::Raster::from_rgba8(white(160, 160).clone()), 20, 10);
        assert_eq!(changed.len(), 9);
        let last = &tiler.tiles()[8];
        assert_eq!((last.col, last.row, last.cols, last.rows), (16, 8, 4, 2));
    }

    #[test]
    fn one_changed_tile_is_one_new_picture_and_one_upload() {
        let mut tiler = Tiler::new(8, 4);
        let mut frame = white(128, 128);
        tiler.update(&crate::Raster::from_rgba8(frame.clone()), 16, 8);
        let before: Vec<(u32, u32)> = tiler
            .tiles()
            .iter()
            .map(|t| (t.picture.id(), t.picture.version()))
            .collect();
        // Fitted to 16 x 8 cells of 8 x 16 pixels: 128 x 128 is already so.
        for x in 70..74 {
            frame.put_pixel(x, 10, Rgba([200, 0, 0, 255]));
        }
        let changed = tiler.update(&crate::Raster::from_rgba8(frame.clone()), 16, 8);
        assert_eq!(changed, [1]);
        let after: Vec<(u32, u32)> = tiler
            .tiles()
            .iter()
            .map(|t| (t.picture.id(), t.picture.version()))
            .collect();
        assert_eq!(before[0], after[0]);
        assert_eq!(before[1].0, after[1].0, "the same id");
        assert_ne!(before[1].1, after[1].1, "a new version");
        let escapes = tiler.encode(&changed, Pixels::Kitty);
        assert_eq!(escapes.len(), 1);
        assert!(escapes[0].contains(&format!("i={}", after[1].0)));
        assert!(tiler.estimate(&changed, Pixels::Kitty) > 0);
    }

    /// A view of 16 x 4 cells onto a document whose row `r` is the grey
    /// `r * 10`, `top` rows down; `mark` paints one pixel of view row 0.
    fn view(top: u32, mark: bool) -> crate::Raster {
        crate::Raster::from_fn(128, 64, move |x, y| {
            if mark && (x, y) == (100, 3) {
                return [255, 0, 0, 255];
            }
            let grey = ((top + y / 16) * 10) as u8;
            [grey, grey, grey, 255]
        })
    }

    #[test]
    fn scrolled_rows_keep_their_pictures_and_only_new_rows_are_sent() {
        let cell = CellPixels::DEFAULT;
        let mut tiler = ScrollTiler::new(8);
        // 16 x 4 cells in tiles of 8 x 1: eight tiles.
        assert_eq!(tiler.update(&view(0, false), 16, 4, cell, 0, 0).len(), 8);
        let before: Vec<(u32, u32)> = tiler
            .tiles()
            .iter()
            .map(|t| (t.picture.id(), t.picture.version()))
            .collect();
        // Two rows down: the last two rows are new, the first two are the
        // old rows 2 and 3, with their pictures.
        let changed = tiler.update(&view(2, false), 16, 4, cell, 2, 0);
        assert_eq!(changed, [4, 5, 6, 7]);
        let after: Vec<(u32, u32)> = tiler
            .tiles()
            .iter()
            .map(|t| (t.picture.id(), t.picture.version()))
            .collect();
        assert_eq!(after[..4], before[4..]);
        assert_eq!(tiler.tiles()[0].row, 0);
        assert_eq!((tiler.tiles()[7].col, tiler.tiles()[7].rows), (8, 1));
        // A pixel changed in a row that stayed: one tile, the same id, a
        // new version.
        let changed = tiler.update(&view(2, true), 16, 4, cell, 2, 0);
        assert_eq!(changed, [1]);
        assert_eq!(tiler.tiles()[1].picture.id(), after[1].0);
        assert_ne!(tiler.tiles()[1].picture.version(), after[1].1);
        assert!(tiler.estimate(&changed, Pixels::Kitty, cell) > 0);
    }

    #[test]
    fn stretched_rows_keep_their_pictures_too() {
        // A frame of 8 x 18 pixels a cell (a browser's) for a terminal of
        // 10 x 20: noise, so any pixel read from another place would show.
        let noise = |x: u32, y: u32| {
            let n = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503);
            [(n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, 255]
        };
        let view = |top: u32| crate::Raster::from_fn(128, 108, move |x, y| noise(x, y + top * 18));
        let cell = CellPixels::new(10, 20);
        let mut tiler = ScrollTiler::new(8);
        // 16 x 6 cells: twelve tiles.
        assert_eq!(tiler.update(&view(0), 16, 6, cell, 0, 0).len(), 12);
        let size = tiler.tiles()[0].picture.image().dimensions();
        assert_eq!(size, (80, 20));
        // Two rows down: the two new rows, and the rows that are or were
        // at the frame's edge (stretching reads one pixel of the row
        // beyond, which an edge row does not have). The two between keep
        // their pictures.
        let changed = tiler.update(&view(2), 16, 6, cell, 2, 0);
        assert_eq!(changed, [0, 1, 6, 7, 8, 9, 10, 11]);
        // Scrolled again, the rows away from the edges still keep theirs.
        let changed = tiler.update(&view(3), 16, 6, cell, 3, 0);
        assert_eq!(changed, [0, 1, 8, 9, 10, 11]);
    }

    #[test]
    fn parts_of_a_stretched_frame_meet_as_the_whole_does() {
        let frame = RgbaImage::from_fn(16, 18, |x, y| {
            Rgba([(x * 16) as u8, (y * 14) as u8, ((x + y) * 7) as u8, 255])
        });
        let stretch = Stretch::new((16, 18), (20, 20));
        let whole = stretch.cut(&frame, 0, 0, 20, 20);
        // Cut in four parts and put together.
        let mut joined = vec![0u8; whole.len()];
        for (x, y) in [(0, 0), (10, 0), (0, 10), (10, 10)] {
            let part = stretch.cut(&frame, x, y, 10, 10);
            for row in 0..10 {
                let to = ((y + row) * 20 + x) as usize * 4;
                let from = (row * 10) as usize * 4;
                joined[to..to + 40].copy_from_slice(&part[from..from + 40]);
            }
        }
        assert_eq!(joined, whole);
        // The same size: the frame, pixel for pixel.
        let same = Stretch::new((16, 18), (16, 18));
        assert_eq!(same.cut(&frame, 0, 0, 16, 18), frame.as_raw().clone());
    }

    #[test]
    fn a_new_phase_cell_size_or_width_starts_again() {
        let cell = CellPixels::DEFAULT;
        let mut tiler = ScrollTiler::new(8);
        tiler.update(&view(0, false), 16, 4, cell, 0, 0);
        assert!(tiler.update(&view(0, false), 16, 4, cell, 0, 0).is_empty());
        // Between two rows: nothing kept lines up.
        assert_eq!(tiler.update(&view(0, false), 16, 4, cell, 0, 7).len(), 8);
        // A larger cell: the frame is stretched to it, every tile is new,
        // and each is cut at the cell's own pixels.
        let big = CellPixels::new(10, 20);
        assert_eq!(tiler.update(&view(0, false), 16, 4, big, 0, 7).len(), 8);
        // Far away: the rows kept are forgotten, and coming back sends
        // them again.
        assert_eq!(tiler.update(&view(0, false), 16, 4, big, 100, 7).len(), 8);
        assert_eq!(tiler.update(&view(0, false), 16, 4, big, 0, 7).len(), 8);
        tiler.clear();
        assert!(tiler.tiles().is_empty());
    }

    #[test]
    fn a_new_size_sends_every_tile_again() {
        let mut tiler = Tiler::default();
        assert_eq!(
            tiler
                .update(&crate::Raster::from_rgba8(white(64, 64).clone()), 8, 4)
                .len(),
            1
        );
        assert_eq!(
            tiler
                .update(&crate::Raster::from_rgba8(white(64, 64).clone()), 16, 4)
                .len(),
            2
        );
        assert_eq!(tiler.size(), (16, 4));
    }
}
