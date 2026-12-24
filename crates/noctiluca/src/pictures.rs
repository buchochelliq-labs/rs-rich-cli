//! Pictures in the views: each media region's picture drawn over its
//! cells, and animated pictures kept moving within a byte budget.
//!
//! Everything here is drawn by our own stack. The page's pictures are
//! rs-rich-art [`Picture`]s, decoded on the tab's worker (the original file
//! the page loaded, else a still of Chrome's pixels); a row of the
//! projection is its text with the rows of the pictures on it spliced in
//! ([`Picture::lines`]), and intuiTUIve's `image_graphics` draws their
//! pixels (Kitty, Sixel, iTerm2) over those cells, clipped to the rows in
//! view. In a terminal without graphics they are half blocks.
//!
//! **Animated GIFs**: Kitty plays an animated picture on its own clock,
//! with no bytes from us per frame. Elsewhere a [`Player`] steps the
//! frames of each one in view, each frame only when its [`Pacer`] (the
//! picture's share of the [`ByteBudget`], at most `[media] fps` a second) has
//! room, stepping down a protocol when the budget is short. Freezing
//! (`media.freeze`) holds every animation on its frame and stops the
//! bytes: Kitty is sent the still frame in place of the animation.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use rich::segment::Segment;
use rich_art::picture::{ByteBudget, Pacer, PixelFormats, Player, picture_bytes};
use rich_intuituive::{ImageFit, ImageView, Picture, Pixels};

use crate::config::Images;
use crate::engine::NodeId;
use crate::layout::Region;
use crate::model::Page;

/// The bounds a page's image is decoded within: 16 megapixels and
/// 256 MiB, under rs-rich-art's defaults. A page's pictures are shrunk to
/// at most 1536 pixels a side once decoded, so a larger one only costs
/// memory while it decodes; several decode at once on worker threads.
pub fn page_limits() -> rich_art::decode::DecodeLimits {
    rich_art::decode::DecodeLimits::default()
        .max_pixels(1 << 24)
        .max_bytes(256 << 20)
}

/// `image` with a play mark drawn into its pixels at its bottom-left: a dark
/// square with a white triangle, as video posters show one. Drawn into the
/// pixels, it shows through every protocol; cells drawn over a Sixel or
/// iTerm2 picture would be covered by it.
pub fn play_mark(image: &rich_art::Raster) -> rich_art::Raster {
    let mut out = image.to_rgba_image();
    let (w, h) = out.dimensions();
    let side = (w.min(h) / 5).clamp(8, 96);
    let (x0, y0) = (0, h.saturating_sub(side));
    for y in y0..h {
        for x in x0..(x0 + side).min(w) {
            // The square, darkening what is under it.
            let pixel = out.get_pixel_mut(x, y);
            for channel in &mut pixel.0[..3] {
                *channel = (u16::from(*channel) * 2 / 10) as u8;
            }
            pixel.0[3] = 255;
            // The triangle, pointing right, in its middle half.
            let (u, v) = (
                f64::from(x - x0) / f64::from(side),
                f64::from(y - y0) / f64::from(side),
            );
            let tip = 0.75 - (v - 0.5).abs() * 1.0;
            if (0.3..=0.75).contains(&u) && (0.25..=0.75).contains(&v) && u <= 0.3 + tip - 0.25 {
                pixel.0 = [255, 255, 255, 255];
            }
        }
    }
    rich_art::Raster::from(out)
}

/// Whether the terminal is at the far end of an SSH link
/// (`SSH_CONNECTION` or `SSH_TTY` set).
pub fn over_ssh() -> bool {
    std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some()
}

/// The protocol pictures are drawn with for `images`.
pub fn pixels(images: Images) -> Pixels {
    match images {
        Images::Auto => Pixels::detect(),
        Images::Kitty => Pixels::Kitty,
        Images::Sixel => Pixels::Sixel,
        Images::Iterm2 => Pixels::Iterm,
        Images::Ansi | Images::None => Pixels::Cells,
    }
}

/// How a region's picture is drawn: filling the region Chrome gave it (as
/// `object-fit: cover` does), through `pixels`.
pub fn view(pixels: Pixels) -> ImageView {
    ImageView::new().fit(ImageFit::Cover).pixels(pixels)
}

/// How far a picture's shape may be from its region's and still be
/// stretched over it: the larger of the two aspect ratios over the
/// smaller. A terminal's cells are not the shape the page was laid out
/// for, so a region in cells is rarely its picture's shape exactly.
pub const STRETCH_WITHIN: f64 = 1.25;

/// How a picture of `size` pixels is drawn in a region of `cols` x `rows`
/// cells of `cell` pixels each, through `pixels`. A region near the
/// picture's shape (within [`STRETCH_WITHIN`]) shows all of it, stretched
/// that little: a gauge keeps its scale's ends, a chart its axes. A
/// region of another shape is the page's own crop (`object-fit: cover`,
/// a thumbnail), and is filled, as [`view`] does.
pub fn fitted(
    pixels: Pixels,
    size: (u32, u32),
    cols: usize,
    rows: usize,
    cell: (f64, f64),
) -> ImageView {
    let region = (cols as f64 * cell.0, rows as f64 * cell.1);
    if size.0 == 0 || size.1 == 0 || region.0 <= 0.0 || region.1 <= 0.0 {
        return view(pixels);
    }
    let (picture, region) = (f64::from(size.0) / f64::from(size.1), region.0 / region.1);
    if picture.max(region) / picture.min(region) <= STRETCH_WITHIN {
        ImageView::new().fit(ImageFit::Stretch).pixels(pixels)
    } else {
        view(pixels)
    }
}

/// A moving picture's frame as shown now, and the protocol it is drawn
/// with (it may have stepped down from the page's).
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    /// The frame shown now.
    pub picture: Picture,
    /// The protocol it is drawn with.
    pub pixels: Pixels,
}

/// The pictures' cells, made once per frame, size and protocol, shared by
/// the rows that show them.
#[derive(Default, Debug)]
pub struct Cells {
    presentation: Option<rich_intuituive::ImagePresentation>,
    /// Two by two pixels a cell where pictures are block characters,
    /// not half blocks' one by two.
    quadrants: bool,
    made: RefCell<HashMap<CellsKey, Rc<Vec<Vec<Segment>>>>>,
}

/// A picture's frame, its size in cells and its protocol.
type CellsKey = (
    u32,
    u32,
    usize,
    usize,
    Pixels,
    Option<(u16, u16)>,
    Option<rich::ColorSystem>,
);

impl Cells {
    /// Share the app's independent fitted-resource and encoding policy.
    pub fn with_presentation(presentation: rich_intuituive::ImagePresentation) -> Self {
        Self {
            presentation: Some(presentation),
            ..Self::default()
        }
    }

    /// Draw pictures that are block characters in quadrants (two by two
    /// pixels a cell, in two colours) when `on`, else in half blocks.
    #[must_use]
    pub fn quadrants(mut self, on: bool) -> Self {
        self.quadrants = on;
        self
    }

    /// `picture`'s cells at `cols` x `rows` through `pixels`.
    pub fn of(
        &self,
        console: &rich::Console,
        picture: &Picture,
        pixels: Pixels,
        cols: usize,
        rows: usize,
    ) -> Rc<Vec<Vec<Segment>>> {
        self.of_with_metrics(console, picture, pixels, cols, rows, None)
    }

    /// Cells drawn using the physical terminal cell dimensions, when known.
    pub fn of_with_metrics(
        &self,
        console: &rich::Console,
        picture: &Picture,
        pixels: Pixels,
        cols: usize,
        rows: usize,
        metrics: Option<(u16, u16)>,
    ) -> Rc<Vec<Vec<Segment>>> {
        let key = (
            picture.id(),
            picture.version(),
            cols,
            rows,
            pixels,
            metrics,
            console.color_system(),
        );
        if let Some(lines) = self.made.borrow().get(&key) {
            return lines.clone();
        }
        // A small picture in a line (one row: an emote, a badge) keeps
        // all of itself; a region fills its box.
        let cell = metrics
            .filter(|&(w, h)| w > 0 && h > 0)
            .map(|(w, h)| rich_art::graphics::CellPixels::new(w.into(), h.into()))
            .unwrap_or_default();
        let view = if rows == 1 {
            ImageView::new().pixels(pixels)
        } else {
            fitted(
                pixels,
                picture.image().dimensions(),
                cols,
                rows,
                (f64::from(cell.width()), f64::from(cell.height())),
            )
        };
        // (A picture in a line of text keeps its one row of half blocks.)
        let view = if self.quadrants && pixels == Pixels::Cells && rows > 1 {
            view.mode(rich_art::ImageMode::Quadrants)
        } else {
            view
        };
        let bound = self.presentation.map(|policy| policy.picture(picture));
        let picture = bound.as_ref().unwrap_or(picture);
        // (A picture in a line of text keeps its one row of half blocks.)
        let tiny = (pixels == Pixels::Cells && tiny(cols, rows))
            .then(|| tiny_cells(picture, cols, rows, self.quadrants && rows > 1))
            .flatten();
        let lines = Rc::new(tiny.unwrap_or_else(|| {
            picture.lines_with_metrics(console, view, cols as u16, rows as u16, cell)
        }));
        let mut made = self.made.borrow_mut();
        // Old frames go; what is on screen is made again at once.
        if made.len() > 512 {
            made.clear();
        }
        made.insert(key, lines.clone());
        lines
    }
}

/// The most cells across and rows down a [tiny](tiny) picture has.
const TINY_COLS: usize = 6;
const TINY_ROWS: usize = 2;

/// Whether a picture of `cols` x `rows` cells is tiny: an icon or a small
/// logo, a few pixels a side in block characters.
pub fn tiny(cols: usize, rows: usize) -> bool {
    cols <= TINY_COLS && rows <= TINY_ROWS
}

/// A [tiny](tiny) picture's cells, in its own colours and shape: its
/// ground (the colour round its edge: the bar it was captured on) and its
/// ink (what differs from it), each of the cells' pixels ink where half
/// of what it covers is, so a stroke too thin for its cells is a partial
/// block, not a box. Averaged as a larger picture is, an
/// icon's thin white strokes on a bar became a grey or pale box; kept
/// apart, they stay white marks on the bar's colour. A picture with no
/// one ground round its edge (a photograph, an emote) is `None`: drawn as
/// any picture is. In quadrants (two by two pixels a cell) where
/// `quadrants`, else half blocks.
pub fn tiny_cells(
    picture: &Picture,
    cols: usize,
    rows: usize,
    quadrants: bool,
) -> Option<Vec<Vec<Segment>>> {
    use rich_art::cells::{CellGlyphs, color_cells};
    let glyphs = if quadrants {
        CellGlyphs::Quadrants
    } else {
        CellGlyphs::Half
    };
    let (across, down) = glyphs.pixels();
    let (width, height) = (cols.max(1) * across, rows.max(1) * down);
    let frame = inked(picture.image(), width, height)?;
    let rgb = |c: [u8; 3]| rich::color::Color::from_rgb(c[0], c[1], c[2]);
    let cells = color_cells(&frame, cols, rows, glyphs)
        .into_iter()
        .map(|line| {
            line.into_iter()
                .map(|cell| {
                    let style = rich::Style::default()
                        .with_color(rgb(cell.fg))
                        .with_bgcolor(rgb(cell.bg));
                    Segment::new(cell.glyph.to_string(), Some(style))
                })
                .collect()
        })
        .collect();
    Some(cells)
}

/// How far apart (the largest difference of a channel) two colours are
/// to be ink and ground.
const INK_APART: i32 = 64;

/// `image` as `width` x `height` pixels of two kinds: ground, and ink
/// where at least half of the pixels a pixel covers is ink (their
/// mean), or as much as any pixel has when none has half; `None` when its
/// edge is not one ground, or it has no ink. Transparent pixels are
/// over black, as the cells take them.
fn inked(image: &rich_art::Raster, width: usize, height: usize) -> Option<rich_art::Raster> {
    let (sw, sh) = image.dimensions();
    let (sw, sh) = (sw as usize, sh as usize);
    if sw < 2 || sh < 2 {
        return None;
    }
    let rgba = image.rgba();
    let pixel = |x: usize, y: usize| -> [i32; 3] {
        let at = (y * sw + x) * 4;
        let alpha = i32::from(rgba[at + 3]);
        [0, 1, 2].map(|c| i32::from(rgba[at + c]) * alpha / 255)
    };
    let apart = |a: [i32; 3], b: [i32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).max().unwrap_or(0);
    // The ground: the commonest colour round the edge, if most of it is.
    let edge: Vec<[i32; 3]> = (0..sw)
        .flat_map(|x| [pixel(x, 0), pixel(x, sh - 1)])
        .chain((1..sh - 1).flat_map(|y| [pixel(0, y), pixel(sw - 1, y)]))
        .collect();
    let near = |c: [i32; 3]| {
        edge.iter()
            .filter(|&&e| apart(e, c) < INK_APART / 2)
            .count()
    };
    let ground = *edge.iter().max_by_key(|&&c| near(c))?;
    if near(ground) * 10 < edge.len() * 7 {
        return None;
    }
    // Each pixel's ink: its mean colour, and the share of what it covers.
    let mut inks = Vec::with_capacity(width * height);
    for y in 0..height {
        let (y0, y1) = (
            y * sh / height,
            ((y + 1) * sh / height).max(y * sh / height + 1),
        );
        for x in 0..width {
            let (x0, x1) = (
                x * sw / width,
                ((x + 1) * sw / width).max(x * sw / width + 1),
            );
            let (mut ink, mut count) = ([0i32; 3], 0usize);
            for sy in y0..y1.min(sh) {
                for sx in x0..x1.min(sw) {
                    let p = pixel(sx, sy);
                    if apart(p, ground) >= INK_APART {
                        count += 1;
                        for c in 0..3 {
                            ink[c] += p[c];
                        }
                    }
                }
            }
            let all = ((y1.min(sh) - y0) * (x1.min(sw) - x0)).max(1);
            let color = ink.map(|c| c / count.max(1) as i32);
            inks.push((color, count as f64 / all as f64));
        }
    }
    // Ink where half of a pixel is, or where the most is when none is
    // half ink: a mark thinner than every pixel still shows.
    let most = inks.iter().map(|&(_, share)| share).fold(0.0, f64::max);
    if most == 0.0 {
        return None;
    }
    let at = most.min(0.5);
    let mut out = Vec::with_capacity(width * height * 4);
    for (color, share) in inks {
        let color = if share >= at { color } else { ground };
        out.extend(color.map(|c| c.clamp(0, 255) as u8));
        out.push(255);
    }
    rich_art::Raster::from_rgba(width as u32, height as u32, out)
}

/// Row `row` of the projection drawn: `line` (the row's text as segments,
/// `width` cells), with the rows of the pictures of the `regions` on it
/// spliced in where they cover it. `picture` gives a region's picture and
/// protocol, if it has one yet; a region with none keeps its text (the
/// alt text and its shading).
pub fn splice(
    console: &rich::Console,
    cells: &Cells,
    line: Vec<Segment>,
    width: usize,
    row: usize,
    regions: &[Region],
    picture: impl Fn(&Region) -> Option<(Picture, Pixels)>,
) -> Vec<Segment> {
    splice_with_metrics(console, cells, line, width, row, regions, picture, None)
}

/// Splice picture cells using measured physical cell dimensions.
#[allow(
    clippy::too_many_arguments,
    reason = "Additive metrics API preserves the public splice signature and caller compatibility"
)]
pub fn splice_with_metrics(
    console: &rich::Console,
    cells: &Cells,
    line: Vec<Segment>,
    width: usize,
    row: usize,
    regions: &[Region],
    picture: impl Fn(&Region) -> Option<(Picture, Pixels)>,
    metrics: Option<(u16, u16)>,
) -> Vec<Segment> {
    let mut line = Segment::adjust_line_length(&line, width, None);
    let mut on: Vec<&Region> = regions
        .iter()
        .filter(|r| r.on(row) && r.column < width)
        .collect();
    on.sort_by_key(|r| r.column);
    for region in on {
        let Some((shown, pixels)) = picture(region) else {
            continue;
        };
        let cols = region.cols.min(width - region.column);
        let lines =
            cells.of_with_metrics(console, &shown, pixels, region.cols, region.rows, metrics);
        let Some(part) = lines.get(row - region.row) else {
            continue;
        };
        // A picture cut at the screen's right edge would draw past it.
        if cols < region.cols {
            continue;
        }
        let part = Segment::adjust_line_length(part, cols, None);
        let mut pieces = Segment::divide(&line, &[region.column, region.column + cols, width]);
        pieces.resize(3, Vec::new());
        let mut joined = std::mem::take(&mut pieces[0]);
        joined.extend(part);
        joined.extend(std::mem::take(&mut pieces[2]));
        line = joined;
    }
    line
}

/// What a cell of half blocks under a moving picture costs the terminal
/// when a frame changes it: true-colour foreground and background, the
/// character, and the painter's moves, about 25 bytes (measured).
const UNDERLAY: u64 = 25;

/// `line` as a row of the page on `backdrop` (a rich style, `on …`): padded
/// to `width` cells, and every cell without a background of its own (not a
/// picture's half block) given the backdrop's. The page colours rule off
/// draws the projected page on white (a light terminal) or black. Text
/// with no colour of its own (a picture's stand-in label) is given the
/// [ink](crate::adapt::ink) that reads on the backdrop, not left to the
/// terminal's foreground, which was chosen for the terminal's ground.
pub fn on_backdrop(line: Vec<Segment>, width: usize, backdrop: &str) -> Vec<Segment> {
    let Ok(back) = rich::Style::parse(backdrop) else {
        return line;
    };
    let inked = back
        .bgcolor()
        .and_then(rich::color::Color::get_truecolor)
        .and_then(|c| rich::Style::parse(crate::adapt::ink([c.red, c.green, c.blue])).ok())
        .map_or_else(|| back.clone(), |ink| back.combine(&ink));
    Segment::adjust_line_length(&line, width, None)
        .into_iter()
        .map(|mut segment| {
            let style = segment.style.take().unwrap_or_default();
            segment.style = Some(if style.bgcolor().is_some() {
                style
            } else if style.color().is_some() {
                back.combine(&style)
            } else {
                inked.combine(&style)
            });
            segment
        })
        .collect()
}

/// The moving pictures: a [`Player`] and a [`Pacer`] per animated picture
/// in view, on a terminal that cannot play animations itself.
pub struct Motion {
    budget: ByteBudget,
    native_animation: bool,
    formats: PixelFormats,
    /// Other moving pictures sharing the budget (videos playing).
    others: usize,
    /// How many animations stepped at the last look.
    moving: usize,
    playing: HashMap<NodeId, Moving>,
    /// Frozen animations' still frames for Kitty, by node.
    stills: HashMap<NodeId, (Picture, Picture)>,
    cell: rich_art::graphics::CellPixels,
}

impl std::fmt::Debug for Motion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Motion")
            .field("budget", &self.budget)
            .field("native_animation", &self.native_animation)
            .field("formats", &self.formats)
            .field("others", &self.others)
            .field("moving", &self.moving)
            .field("stills", &self.stills)
            .field("cell", &self.cell)
            .finish_non_exhaustive()
    }
}

struct Moving {
    /// The animation it plays: a new one (a new page) starts again.
    of: Picture,
    player: Player,
    pacer: Pacer,
    /// [`picture_bytes`] of its id when it last stepped.
    bytes: u64,
    cell: rich_art::graphics::CellPixels,
    geometry: (usize, usize),
    stale_bytes: bool,
}

impl Default for Motion {
    fn default() -> Self {
        Motion::new(ByteBudget::guess())
    }
}

impl Motion {
    /// No moving picture yet, sharing `budget`.
    pub fn new(budget: ByteBudget) -> Motion {
        Motion {
            budget,
            native_animation: true,
            formats: PixelFormats::all(),
            others: 0,
            moving: 0,
            playing: HashMap::new(),
            stills: HashMap::new(),
            cell: rich_art::graphics::CellPixels::DEFAULT,
        }
    }

    /// Software fallback and supported formats from the same policy as first paint.
    pub fn with_presentation(
        budget: ByteBudget,
        presentation: rich_intuituive::ImagePresentation,
    ) -> Self {
        Self {
            native_animation: presentation.kitty_features().native_animation,
            formats: presentation.formats(),
            ..Self::new(budget)
        }
    }

    /// The budget it keeps to.
    pub fn budget(&self) -> ByteBudget {
        self.budget
    }

    /// Keep to `budget` from now on, sharing it with `others` moving
    /// pictures (videos playing).
    pub fn share_with(&mut self, budget: ByteBudget, others: usize) {
        self.budget = budget;
        self.others = others;
    }

    /// Select the physical cell size used to estimate animated frame costs.
    pub fn set_cell_pixels(&mut self, cell: rich_art::graphics::CellPixels) {
        self.cell = cell;
    }

    /// The projection is hidden: release unshown reservations while keeping
    /// counted bytes in the rolling windows in case it becomes visible again.
    pub(crate) fn hide(&mut self) {
        for moving in self.playing.values_mut() {
            if moving.pacer.cancel_pending() {
                moving.stale_bytes = true;
            }
        }
        self.moving = 0;
    }

    /// How many animations it stepped at its last look: what it takes of
    /// the shared budget. Kitty plays its own, for no bytes.
    pub fn moving_count(&self) -> usize {
        self.moving
    }

    /// Step the animated pictures of `page` whose regions are on rows
    /// `rows` (those in view) at `now`, drawn with `pixels`. `frozen` holds
    /// them all still. Returns each animated picture's frame to show now,
    /// by node (Kitty's: the animation itself, which Kitty plays, or its
    /// still frame when frozen).
    pub fn step(
        &mut self,
        page: &Page,
        regions: &[Region],
        rows: std::ops::Range<usize>,
        pixels: Pixels,
        frozen: bool,
        now: Instant,
    ) -> HashMap<NodeId, Live> {
        let mut out = HashMap::new();
        let in_view: Vec<&Region> = regions
            .iter()
            .filter(|r| r.row < rows.end && rows.start < r.row + r.rows)
            .filter(|r| {
                page.media
                    .get(r.media)
                    .and_then(|m| m.picture.as_ref())
                    .is_some_and(Picture::is_animated)
            })
            .collect();
        // Kitty plays animations itself: only the others share the bytes.
        self.moving = if (pixels == Pixels::Kitty && self.native_animation) || frozen {
            0
        } else {
            in_view.len()
        };
        let share = 1.0 / (self.moving + self.others).max(1) as f64;
        let budget = self.budget;
        let cell = self.cell;
        let mut seen = Vec::new();
        for region in in_view {
            let media = &page.media[region.media];
            let Some(animation) = media.picture.clone() else {
                continue;
            };
            seen.push(media.node);
            if pixels == Pixels::Kitty && self.native_animation {
                // Kitty plays it; frozen, the still frame stands in.
                let picture = if frozen {
                    self.still(media.node, &animation)
                } else {
                    animation
                };
                out.insert(media.node, Live { picture, pixels });
                continue;
            }
            let moving = self.moving(media.node, &animation, region, pixels, now, cell);
            let metrics_changed = moving.cell != cell;
            let geometry_changed = moving.geometry != (region.cols, region.rows);
            let id = moving.player.frame().id();
            let counted = picture_bytes(id);
            let spent = counted.saturating_sub(moving.bytes);
            moving.bytes = counted;
            if spent > 0 {
                moving.pacer.observe_bytes(
                    now,
                    spent + (region.cols * region.rows) as u64 * UNDERLAY,
                    moving.pacer.pixels() != Pixels::Cells
                        && !metrics_changed
                        && !geometry_changed
                        && !moving.stale_bytes,
                );
                moving.stale_bytes = false;
            }
            if metrics_changed || geometry_changed {
                moving.pacer.cancel_pending();
                moving.pacer.set_cell_pixels(cell);
                moving.cell = cell;
                moving.geometry = (region.cols, region.rows);
                // A frame already shown may be counted after this transition.
                moving.stale_bytes = spent == 0;
            }
            // Short of bytes from the start (its estimate under the floor):
            // step down before sending a frame at all.
            let before = moving.pacer.pixels();
            while moving.pacer.settle(&budget, share) {}
            if moving.pacer.pixels() != before {
                moving.pacer.cancel_pending();
                moving.stale_bytes = true;
            }
            if !frozen && moving.player.due(now) {
                // Retain the displayed frame's reservation until the new
                // frame has actually been admitted as its replacement.
                if moving.pacer.due_replacing_pending(now, &budget, share) {
                    // Motion and the graphics painter run on the same app
                    // thread: the counter was read above, and an unpainted
                    // frame cannot be drawn after this replacement.
                    moving.pacer.cancel_pending();
                    if moving.pacer.pixels() == Pixels::Cells {
                        moving.pacer.sent(now, None);
                    } else {
                        moving.pacer.schedule(now);
                    }
                    moving.player.advance(now);
                    moving.pacer.settle(&budget, share);
                }
            }
            out.insert(
                media.node,
                Live {
                    picture: moving.player.frame().clone(),
                    pixels: moving.pacer.pixels(),
                },
            );
        }
        // Out of view, an animation forgets its place.
        self.playing.retain(|node, _| seen.contains(node));
        self.stills.retain(|node, _| seen.contains(node));
        out
    }

    fn moving(
        &mut self,
        node: NodeId,
        animation: &Picture,
        region: &Region,
        pixels: Pixels,
        now: Instant,
        cell: rich_art::graphics::CellPixels,
    ) -> &mut Moving {
        let stale = self.playing.get(&node).is_none_or(|m| m.of != *animation);
        if stale && let Some(player) = Player::new(animation, now) {
            let mut pacer = Pacer::with_formats(pixels, region.cols, region.rows, self.formats);
            pacer.set_cell_pixels(cell);
            self.playing.insert(
                node,
                Moving {
                    of: animation.clone(),
                    bytes: picture_bytes(animation.id()),
                    cell,
                    geometry: (region.cols, region.rows),
                    stale_bytes: false,
                    player,
                    pacer,
                },
            );
        }
        let moving = self.playing.get_mut(&node).expect("made above");
        moving.pacer.resize(region.cols, region.rows);
        moving
    }

    /// The still frame Kitty is sent for a frozen animation, made once.
    fn still(&mut self, node: NodeId, animation: &Picture) -> Picture {
        match self.stills.get(&node) {
            Some((of, still)) if of == animation => still.clone(),
            _ => {
                let still = animation.still();
                self.stills.insert(node, (animation.clone(), still.clone()));
                still
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_region_near_its_pictures_shape_shows_all_of_it() {
        use rich_art::ImageFit;
        // A 320 x 220 drawing in 40 x 12 cells of 10 x 20 pixels: the
        // region is 15% wider in shape, so it is stretched, not cropped.
        let near = super::fitted(Pixels::Cells, (320, 220), 40, 12, (10.0, 20.0));
        assert_eq!(near.fit, Some(ImageFit::Stretch));
        // A wide thumbnail in a square box is the page's crop.
        let far = super::fitted(Pixels::Cells, (640, 360), 10, 5, (10.0, 20.0));
        assert_eq!(far.fit, Some(ImageFit::Cover));
        // Nothing to measure: as before.
        let empty = super::fitted(Pixels::Cells, (0, 0), 10, 5, (10.0, 20.0));
        assert_eq!(empty.fit, Some(ImageFit::Cover));
    }

    #[test]
    fn block_pictures_are_quadrants_when_asked() {
        let console = rich::Console::builder()
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        // White above a diagonal, black under it: the cells on it hold
        // both, cut slantwise.
        let mut pixels = Vec::new();
        for y in 0..16 {
            for x in 0..16 {
                let v = if x > y { 255 } else { 0 };
                pixels.extend([v, v, v, 255]);
            }
        }
        let picture = Picture::from_rgba(16, 16, pixels).unwrap();
        let text = |cells: &Cells| -> String {
            cells
                .of(&console, &picture, Pixels::Cells, 8, 4)
                .iter()
                .flat_map(|line| line.iter().map(|s| s.text.to_string()))
                .collect()
        };
        let halves = text(&Cells::default());
        assert!(halves.chars().all(|c| "▀▄█ ".contains(c)), "{halves:?}");
        let quadrants = text(&Cells::default().quadrants(true));
        assert!(
            quadrants.chars().any(|c| "▌▐▘▝▖▗▚▞▙▛▜▟".contains(c)),
            "a cell cut another way than across: {quadrants:?}"
        );
    }

    #[test]
    fn a_play_mark_is_drawn_into_the_pixels() {
        let poster = rich_art::Raster::filled(100, 50, [200, 100, 50, 255]);
        let marked = super::play_mark(&poster);
        // Its top right is untouched; its bottom left is darkened, with
        // white in the middle of the mark.
        assert_eq!(marked.pixel(99, 0), Some([200, 100, 50, 255]));
        assert_eq!(marked.pixel(0, 49), Some([40, 20, 10, 255]));
        assert_eq!(marked.pixel(4, 45), Some([255, 255, 255, 255]));
        assert_eq!(marked.dimensions(), (100, 50));
    }

    use super::*;
    use image::{Rgba, RgbaImage};
    use rich_art::graphics::AnimationFrame;
    use std::time::Duration;

    #[test]
    fn cells_reuse_matching_metrics_and_rebuild_for_changed_aspect() {
        let picture = Picture::new(rich_art::Raster::from(image::DynamicImage::ImageRgba8(
            RgbaImage::from_fn(12, 8, |x, _| Rgba([(x * 20) as u8, 0, 0, 255])),
        )));
        let console = rich::Console::builder().width(4).build();
        let cache = Cells::default();
        let normal = cache.of_with_metrics(&console, &picture, Pixels::Cells, 4, 4, Some((8, 16)));
        let same = cache.of_with_metrics(&console, &picture, Pixels::Cells, 4, 4, Some((8, 16)));
        let square = cache.of_with_metrics(&console, &picture, Pixels::Cells, 4, 4, Some((12, 12)));
        assert!(Rc::ptr_eq(&normal, &same));
        assert!(!Rc::ptr_eq(&normal, &square));
        assert_ne!(*normal, *square);
    }

    fn gif() -> Picture {
        Picture::animated(
            (0..4u8)
                .map(|k| AnimationFrame {
                    image: rich_art::Raster::from(RgbaImage::from_pixel(
                        16,
                        16,
                        Rgba([k * 60, 0, 0, 255]),
                    )),
                    delay: Duration::from_millis(50),
                })
                .collect(),
        )
        .unwrap()
    }

    fn page_with(picture: Picture) -> Page {
        let mut page = Page::default();
        page.media.push(crate::model::Media {
            node: 7,
            kind: crate::model::MediaKind::Image,
            rect: crate::engine::Rect::new(0.0, 0.0, 80.0, 72.0),
            alt: String::new(),
            src: String::new(),
            still: None,
            picture: Some(picture),
            captioned: false,
            credit: String::new(),
            figure_caption: false,
            captured: false,
            playback: None,
            poster: String::new(),
            controls: false,
            autoplay: false,
            empty_alt: false,
            aria_hidden: false,
            in_label: false,
            revision: 0,
            text: String::new(),
            pending: false,
            empty: false,
            painted: None,
        });
        page
    }

    const REGION: Region = Region {
        row: 2,
        column: 0,
        cols: 10,
        rows: 4,
        media: 0,
    };

    #[test]
    fn a_gif_steps_within_its_ceiling_and_holds_when_frozen() {
        let page = page_with(gif());
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        let mut versions = Vec::new();
        for tick in 0..100u64 {
            let now = start + Duration::from_millis(tick * 10);
            let shown = motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, now);
            versions.push(shown[&7].picture.version());
        }
        versions.dedup();
        // 50 ms frames, capped at 8 a second: about 8 changes in a second.
        assert!((6..=10).contains(&versions.len()), "{versions:?}");
        // Frozen: nothing moves.
        let held = motion.step(&page, &[REGION], 0..10, Pixels::Sixel, true, start)[&7]
            .picture
            .clone();
        for tick in 0..50u64 {
            let now = start + Duration::from_millis(1000 + tick * 10);
            let shown = motion.step(&page, &[REGION], 0..10, Pixels::Sixel, true, now);
            assert_eq!(shown[&7].picture, held);
        }
        // Out of view: not stepped, not shown.
        assert!(
            motion
                .step(&page, &[REGION], 20..30, Pixels::Sixel, false, start)
                .is_empty()
        );
    }

    #[test]
    fn changed_cell_geometry_keeps_old_bytes_out_of_new_estimate() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        rich_art::picture::count_picture_bytes(id, 12_345);
        let resized = Region { cols: 8, ..REGION };
        motion.step(
            &page,
            &[resized],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(125),
        );
        let pacer = &motion.playing[&7].pacer;
        assert_eq!(
            pacer.recent_bytes(),
            12_345 + (resized.cols * resized.rows) as u64 * UNDERLAY
        );
        assert_eq!(
            pacer.bytes_per_frame() as u64,
            Pacer::estimate(Pixels::Sixel, resized.cols, resized.rows)
        );
    }

    #[test]
    fn leaving_the_view_cancels_unseen_reservations_without_losing_bytes() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(125),
        );
        motion.hide();
        assert!(!motion.playing.get_mut(&7).unwrap().pacer.cancel_pending());
        rich_art::picture::count_picture_bytes(id, 4000);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            true,
            start + Duration::from_millis(130),
        );
        assert_eq!(motion.playing[&7].pacer.recent_bytes(), 5000);
    }

    #[test]
    fn freezing_keeps_unobserved_displayed_frame_reservation() {
        let page = page_with(gif());
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(125),
        );
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            true,
            start + Duration::from_millis(130),
        );
        assert!(
            motion.playing.get_mut(&7).unwrap().pacer.cancel_pending(),
            "the frozen frame remains eligible to paint"
        );
    }

    #[test]
    fn driver_paints_replacement_synchronously_and_pacer_learns_each_actual_cost() {
        use rich_intuituive::{App, image_graphics, picture_of, signal};
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        let initial = motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start)[&7]
            .picture
            .clone();
        let handle = std::rc::Rc::new(std::cell::Cell::new(None));
        let stored = handle.clone();
        let app = App::new(move || {
            let shown = signal(Some(initial.clone()));
            stored.set(Some(shown));
            picture_of(move || shown.get(), view(Pixels::Sixel)).fixed(4)
        })
        .graphics(image_graphics());
        let mut driver = app.driver(10, 4);
        let shown = handle.get().unwrap();
        let mut prior_cost = None;
        for cycle in 0..2u64 {
            let base = cycle * 250;
            let a = motion.step(
                &page,
                &[REGION],
                0..10,
                Pixels::Sixel,
                false,
                start + Duration::from_millis(base + 125),
            )[&7]
                .picture
                .clone();
            shown.set(Some(a.clone()));
            // A is superseded before any Driver render can paint it.
            let b = motion.step(
                &page,
                &[REGION],
                0..10,
                Pixels::Sixel,
                false,
                start + Duration::from_millis(base + 250),
            )[&7]
                .picture
                .clone();
            assert_ne!(a.version(), b.version());
            shown.set(Some(b));
            let before = picture_bytes(id);
            driver.update(Duration::from_millis(base + 250));
            let output = driver.render().unwrap_or_default();
            assert!(
                output.contains("\x1bP"),
                "the replacement must actually be painted"
            );
            let actual = picture_bytes(id) - before + (REGION.cols * REGION.rows) as u64 * UNDERLAY;
            assert!(actual > (REGION.cols * REGION.rows) as u64 * UNDERLAY);
            motion.step(
                &page,
                &[REGION],
                0..10,
                Pixels::Sixel,
                false,
                start + Duration::from_millis(base + 260),
            );
            let pacer = &mut motion.playing.get_mut(&7).unwrap().pacer;
            let expected =
                prior_cost.map_or(actual as f64, |old: f64| old * 0.7 + actual as f64 * 0.3);
            assert!((pacer.bytes_per_frame() - expected).abs() < 0.001);
            assert!(
                !pacer.cancel_pending(),
                "the painted replacement must reconcile its reservation"
            );
            prior_cost = Some(expected);
        }
    }

    #[test]
    fn unseen_gif_frame_reservation_is_replaced_before_next_due_check() {
        let page = page_with(gif());
        let region = Region {
            cols: 1,
            rows: 1,
            ..REGION
        };
        let mut motion = Motion::new(ByteBudget::new(1000));
        let start = Instant::now();
        motion.step(&page, &[region], 0..10, Pixels::Sixel, false, start);
        motion
            .playing
            .get_mut(&7)
            .unwrap()
            .pacer
            .observe_bytes(start, 1900, false);
        let first = motion.step(
            &page,
            &[region],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(125),
        )[&7]
            .picture
            .version();
        let second = motion.step(
            &page,
            &[region],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(250),
        )[&7]
            .picture
            .version();
        assert_ne!(
            first, second,
            "an unseen superseded frame must not hold the budget"
        );
    }

    #[test]
    fn changed_metrics_at_due_tick_account_old_bytes_without_teaching_new_cost() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        rich_art::picture::count_picture_bytes(id, 43_210);
        motion.set_cell_pixels(rich_art::graphics::CellPixels::new(12, 24));
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(125),
        );
        let pacer = &motion.playing[&7].pacer;
        assert_eq!(
            pacer.recent_bytes(),
            43_210 + (REGION.cols * REGION.rows) as u64 * UNDERLAY
        );
        assert_eq!(
            pacer.bytes_per_frame() as u64,
            Pacer::estimate_with_metrics(
                Pixels::Sixel,
                REGION.cols,
                REGION.rows,
                rich_art::graphics::CellPixels::new(12, 24)
            )
        );
    }

    #[test]
    fn frozen_metric_change_accounts_late_old_bytes_without_teaching_new_cost() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        motion.set_cell_pixels(rich_art::graphics::CellPixels::new(12, 24));
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            true,
            start + Duration::from_millis(10),
        );
        rich_art::picture::count_picture_bytes(id, 57_890);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            true,
            start + Duration::from_millis(20),
        );
        let pacer = &motion.playing[&7].pacer;
        assert_eq!(
            pacer.recent_bytes(),
            57_890 + (REGION.cols * REGION.rows) as u64 * UNDERLAY
        );
        assert_eq!(
            pacer.bytes_per_frame() as u64,
            Pacer::estimate_with_metrics(
                Pixels::Sixel,
                REGION.cols,
                REGION.rows,
                rich_art::graphics::CellPixels::new(12, 24)
            )
        );
        // Once a frame at the new size is drawn, its observed cost can
        // become the measurement without losing the earlier window bytes.
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(125),
        );
        rich_art::picture::count_picture_bytes(id, 9_000);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(130),
        );
        let pacer = &motion.playing[&7].pacer;
        assert_eq!(pacer.recent_bytes(), 68_890);
        assert_eq!(pacer.bytes_per_frame(), 10_000.0);
    }

    #[test]
    fn late_old_protocol_bytes_do_not_teach_new_protocol_cost() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Iterm, false, start);
        motion.budget = ByteBudget::new(12_000);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Iterm,
            false,
            start + Duration::from_millis(10),
        );
        assert_eq!(motion.playing[&7].pacer.pixels(), Pixels::Sixel);
        rich_art::picture::count_picture_bytes(id, 4300);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Iterm,
            false,
            start + Duration::from_millis(20),
        );
        let pacer = &motion.playing[&7].pacer;
        assert_eq!(pacer.recent_bytes(), 5300);
        assert_eq!(
            pacer.bytes_per_frame() as u64,
            Pacer::estimate(Pixels::Sixel, REGION.cols, REGION.rows)
        );
    }

    #[test]
    fn late_graphics_bytes_are_counted_after_pacer_steps_to_cells() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        motion.budget = ByteBudget::new(1);
        motion.set_cell_pixels(rich_art::graphics::CellPixels::new(12, 24));
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            true,
            start + Duration::from_millis(10),
        );
        assert_eq!(motion.playing[&7].pacer.pixels(), Pixels::Cells);
        rich_art::picture::count_picture_bytes(id, 10_000);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            true,
            start + Duration::from_millis(20),
        );
        assert_eq!(motion.playing[&7].pacer.recent_bytes(), 11_000);
    }

    #[test]
    fn first_frame_at_nondefault_metrics_teaches_its_actual_cost() {
        let animation = gif();
        let id = animation.id();
        let page = page_with(animation);
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        motion.set_cell_pixels(rich_art::graphics::CellPixels::new(12, 24));
        let start = Instant::now();
        motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, start);
        rich_art::picture::count_picture_bytes(id, 7_300);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            start + Duration::from_millis(10),
        );
        let pacer = &motion.playing[&7].pacer;
        assert_eq!(pacer.recent_bytes(), 8_300);
        assert_eq!(pacer.bytes_per_frame(), 8_300.0);
    }

    #[test]
    fn animated_picture_budget_uses_selected_metrics() {
        let page = page_with(gif());
        let mut motion = Motion::new(ByteBudget::new(10_000_000));
        let cell = rich_art::graphics::CellPixels::new(12, 24);
        motion.set_cell_pixels(cell);
        motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Sixel,
            false,
            Instant::now(),
        );
        assert_eq!(
            motion.playing[&7].pacer.bytes_per_frame() as u64,
            Pacer::estimate_with_metrics(Pixels::Sixel, REGION.cols, REGION.rows, cell)
        );
    }

    #[test]
    fn restricted_kitty_uses_software_frames() {
        let animation = gif();
        let page = page_with(animation.clone());
        let presentation = rich_intuituive::ImagePresentation::new(
            Pixels::Kitty,
            rich_intuituive::KittyFeatures::default()
                .unicode_placeholders(true)
                .native_animation(false),
            PixelFormats::cells().with(Pixels::Kitty),
        );
        let mut motion = Motion::with_presentation(ByteBudget::new(10_000_000), presentation);
        let now = Instant::now();
        let first = motion.step(&page, &[REGION], 0..10, Pixels::Kitty, false, now);
        let next = motion.step(
            &page,
            &[REGION],
            0..10,
            Pixels::Kitty,
            false,
            now + Duration::from_millis(150),
        );
        assert!(!first[&7].picture.is_animated());
        assert_eq!(first[&7].picture.id(), animation.id());
        assert_ne!(first[&7].picture.image(), next[&7].picture.image());
        assert_eq!(motion.moving, 1);
    }

    #[test]
    fn kitty_plays_it_and_frozen_gets_a_still() {
        let animation = gif();
        let page = page_with(animation.clone());
        let mut motion = Motion::default();
        let now = Instant::now();
        let shown = motion.step(&page, &[REGION], 0..10, Pixels::Kitty, false, now);
        assert_eq!(shown[&7].picture, animation);
        let frozen = motion.step(&page, &[REGION], 0..10, Pixels::Kitty, true, now);
        assert!(!frozen[&7].picture.is_animated());
        assert_eq!(frozen[&7].picture.id(), animation.id());
    }

    #[test]
    fn a_slow_terminal_steps_down_to_cells() {
        let page = page_with(gif());
        // 20 kB a second for a 10 x 4 region of Sixel frames.
        let mut motion = Motion::new(ByteBudget::new(2_000));
        let start = Instant::now();
        let mut last = Pixels::Sixel;
        for tick in 0..300u64 {
            let now = start + Duration::from_millis(tick * 10);
            last = motion.step(&page, &[REGION], 0..10, Pixels::Sixel, false, now)[&7].pixels;
        }
        assert_eq!(last, Pixels::Cells);
    }

    #[test]
    fn the_backdrop_fills_the_row_under_the_text() {
        let line = vec![
            Segment::new("ink", rich::Style::parse("rgb(17,17,17)").ok()),
            Segment::new("▀", rich::Style::parse("red on blue").ok()),
        ];
        let out = on_backdrop(
            line,
            10,
            crate::adapt::backdrop(crate::adapt::Background::Light),
        );
        assert_eq!(
            out.iter()
                .map(|s| rich::cells::cell_len(&s.text))
                .sum::<usize>(),
            10
        );
        let white_style = rich::Style::parse("on rgb(255,255,255)").unwrap();
        let white = white_style.bgcolor();
        let bg = |s: &Segment| s.style.as_ref().and_then(|s| s.bgcolor().cloned());
        // The text and the padding are on white; a picture's cell keeps its own.
        assert_eq!(bg(&out[0]).as_ref(), white);
        assert_eq!(bg(out.last().unwrap()).as_ref(), white);
        assert_ne!(bg(&out[1]).as_ref(), white);
    }

    #[test]
    fn text_without_a_colour_of_its_own_reads_on_the_backdrop() {
        // A picture's stand-in label (`italic dim`) has no colour: on a
        // backdrop the page owns it would take the terminal's own
        // foreground, light on a dark terminal, over a light backdrop.
        for (backdrop, ink) in [
            ("on rgb(201,201,204)", (0, 0, 0)),
            ("on rgb(20,20,24)", (255, 255, 255)),
        ] {
            let line = vec![
                Segment::new("Lantern", rich::Style::parse("italic dim").ok()),
                Segment::new("kept", rich::Style::parse("rgb(17,17,17)").ok()),
            ];
            let out = on_backdrop(line, 20, backdrop);
            let fg = |s: &Segment| {
                s.style
                    .as_ref()
                    .and_then(|s| s.color()?.get_truecolor())
                    .map(|c| (c.red, c.green, c.blue))
            };
            assert_eq!(fg(&out[0]), Some(ink), "{backdrop}");
            assert!(out[0].style.as_ref().unwrap().italic() == Some(true));
            assert_eq!(fg(&out[1]), Some((17, 17, 17)), "{backdrop}");
        }
    }

    #[test]
    fn a_picture_is_spliced_into_its_rows() {
        let console = rich::Console::builder().width(20).build();
        let cells = Cells::default();
        let picture = Picture::new(rich_art::Raster::from(image::DynamicImage::ImageRgba8(
            RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255])),
        )));
        let region = Region {
            row: 0,
            column: 4,
            cols: 6,
            rows: 2,
            media: 0,
        };
        let line = vec![Segment::new("abcd░░░░░░efgh", None)];
        let out = splice(&console, &cells, line, 20, 1, &[region], |_| {
            Some((picture.clone(), Pixels::Cells))
        });
        let text: String = out.iter().map(|s| s.text.as_str()).collect();
        assert!(text.starts_with("abcd"), "{text:?}");
        assert_eq!(&text.chars().skip(10).take(4).collect::<String>(), "efgh");
        assert!(!text.contains('░'), "{text:?}");
        assert_eq!(rich::cells::cell_len(&text), 20);
        // A row the region does not cover keeps its text.
        let line = vec![Segment::new("abcd░░░░░░efgh", None)];
        let out = splice(&console, &cells, line, 20, 2, &[region], |_| {
            Some((picture.clone(), Pixels::Cells))
        });
        assert!(out.iter().any(|s| s.text.contains('░')));
    }

    #[test]
    fn a_tiny_icon_keeps_its_ink_not_the_mean() {
        // Three white bars 3 px high on a blue bar, 20 px square, in two
        // cells of half blocks: averaged, two pale boxes; as marks, white
        // on the bar's blue.
        let image = rich_art::Raster::from_fn(20, 20, |_, y| {
            if matches!(y, 3..=5 | 9..=11 | 15..=17) {
                [255, 255, 255, 255]
            } else {
                [28, 95, 191, 255]
            }
        });
        let picture = Picture::new(image);
        assert!(tiny(2, 1) && !tiny(7, 1) && !tiny(2, 3));
        let lines = tiny_cells(&picture, 2, 1, false).unwrap();
        let rgb = |c: Option<&rich::color::Color>| {
            c.and_then(rich::color::Color::get_truecolor)
                .map(|t| [t.red, t.green, t.blue])
        };
        let cells: Vec<_> = lines[0]
            .iter()
            .filter_map(|s| s.style.as_ref())
            .map(|style| (rgb(style.color()), rgb(style.bgcolor())))
            .collect();
        assert_eq!(cells.len(), 2);
        assert!(
            cells.iter().any(|(fg, _)| *fg == Some([255; 3]))
                && cells.iter().all(|(_, bg)| *bg == Some([28, 95, 191])),
            "{cells:?}"
        );
    }
}
