//! A whole frame as coloured block cells: each cell of a grid shows a
//! small rectangle of the frame in two colours, through a half block (one
//! pixel across, two down), a quadrant (two by two) or a sextant (two by
//! three: Unicode 13's "Symbols for Legacy Computing", which a terminal
//! draws itself or a font must have).
//!
//! It is the cheap path for a frame that changes often (a browser's
//! viewport, an emulator's screen) where the terminal has no graphics
//! protocol: no palette, no dithering, no transparency, straight to cells
//! a caller composes with text of its own. [`ImageArt`](crate::ImageArt)
//! is the renderable for a picture, with every colour mode.
//!
//! Each of a cell's pixels is the mean of the frame's pixels under it
//! (colour averaging, so thin lines and text become a tint, not noise).
//! [`color_cells_with`] and [`Pooling::Marks`] keep a thin mark on a
//! flat ground instead (a bullet, an underline, a rule): where a few of
//! the pixels under one are ink on a ground of one colour, it is the
//! ink's colour, not a tint of the ground.
//! The cell's two colours are the best split of its pixels in two groups
//! along their brightness: the split with the least squared error, each
//! group drawn in its mean. A cell of one colour is a space on that
//! colour.
//!
//! ```
//! use rich_art::Raster;
//! use rich_art::cells::{CellGlyphs, color_cells};
//!
//! // Left half black, right half white, in one cell of sextants: the
//! // lighter pixels are painted, on the darker ones.
//! let frame = Raster::from_fn(8, 12, |x, _| if x < 4 { [0, 0, 0, 255] } else { [255; 4] });
//! let cells = color_cells(&frame, 1, 1, CellGlyphs::Sextants);
//! assert_eq!(cells[0][0].glyph, '▐');
//! assert_eq!((cells[0][0].fg, cells[0][0].bg), ([255, 255, 255], [0, 0, 0]));
//! ```

use crate::Raster;

/// Which block characters a cell is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellGlyphs {
    /// Half blocks (`▀`): one pixel across and two down. In every font.
    Half,
    /// Quadrants (`▘ ▝ ▖ ▗ ▚ ▞ …`): two by two. In nearly every font.
    #[default]
    Quadrants,
    /// Sextants (`🬀 … 🬻`): two by three, the nearest to square pixels in
    /// a cell twice as tall as wide. Unicode 13: a terminal that draws
    /// block characters itself has them; an older font may not.
    Sextants,
}

impl CellGlyphs {
    /// The pixels a cell holds: across and down.
    pub fn pixels(self) -> (usize, usize) {
        match self {
            CellGlyphs::Half => (1, 2),
            CellGlyphs::Quadrants => (2, 2),
            CellGlyphs::Sextants => (2, 3),
        }
    }

    /// `half`, `quadrants` or `sextants`.
    pub fn parse(text: &str) -> Option<CellGlyphs> {
        match text {
            "half" => Some(CellGlyphs::Half),
            "quadrants" => Some(CellGlyphs::Quadrants),
            "sextants" => Some(CellGlyphs::Sextants),
            _ => None,
        }
    }

    /// Its name, as [`parse`](Self::parse) reads it.
    pub fn name(self) -> &'static str {
        match self {
            CellGlyphs::Half => "half",
            CellGlyphs::Quadrants => "quadrants",
            CellGlyphs::Sextants => "sextants",
        }
    }

    /// The character whose painted pixels are `mask`: bit `i` is the
    /// cell's pixel `i`, counted across then down.
    fn glyph(self, mask: u8) -> char {
        match self {
            CellGlyphs::Half => match mask & 3 {
                0 => ' ',
                1 => '▀',
                2 => '▄',
                _ => '█',
            },
            CellGlyphs::Quadrants => match mask & 15 {
                0 => ' ',
                1 => '▘',
                2 => '▝',
                3 => '▀',
                4 => '▖',
                5 => '▌',
                6 => '▞',
                7 => '▛',
                8 => '▗',
                9 => '▚',
                10 => '▐',
                11 => '▜',
                12 => '▄',
                13 => '▙',
                14 => '▟',
                _ => '█',
            },
            CellGlyphs::Sextants => match mask & 63 {
                0 => ' ',
                // The two columns are the half blocks, not sextants.
                21 => '▌',
                42 => '▐',
                63 => '█',
                mask => {
                    let skipped = u32::from(mask > 21) + u32::from(mask > 42);
                    char::from_u32(0x1FB00 + u32::from(mask) - 1 - skipped).unwrap_or('█')
                }
            },
        }
    }
}

/// One cell: its character, and the colours of its painted pixels and of
/// the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorCell {
    /// The block character (a space when the cell is one colour).
    pub glyph: char,
    /// The colour of the pixels the character paints.
    pub fg: [u8; 3],
    /// The colour of the others: the cell's background.
    pub bg: [u8; 3],
}

/// How the frame's pixels under one pixel of a cell become its colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Pooling {
    /// Their mean: a thin line or small type is a tint, never noise. For
    /// pictures and video.
    #[default]
    Mean,
    /// Their mean, but for a thin mark on a flat ground: where most of
    /// them are one colour (the ground) and a few stand out from it by a
    /// quarter of the brightness range or more (ink), the ink's colour.
    /// A bullet, an underline or a rule a pixel high stays a mark, at
    /// the cost of drawing it heavier than it is. For pages and screens.
    Marks,
}

/// `frame` stretched over `cols` x `rows` cells of `glyphs`, row by row.
/// Transparent pixels count as black. An empty frame gives black cells.
pub fn color_cells(
    frame: &Raster,
    cols: usize,
    rows: usize,
    glyphs: CellGlyphs,
) -> Vec<Vec<ColorCell>> {
    color_cells_with(frame, cols, rows, glyphs, Pooling::Mean)
}

/// [`color_cells`], with the frame's pixels under each of a cell's pixels
/// pooled as `pooling` says.
///
/// ```
/// use rich_art::Raster;
/// use rich_art::cells::{CellGlyphs, Pooling, color_cells, color_cells_with};
///
/// // A dot of ink two pixels across on white, in a cell of 8 x 16: in
/// // its top left quarter.
/// let dot = Raster::from_fn(8, 16, |x, y| {
///     if (1..3).contains(&x) && (2..4).contains(&y) { [0, 0, 0, 255] } else { [255; 4] }
/// });
/// let tint = color_cells(&dot, 1, 1, CellGlyphs::Quadrants)[0][0];
/// let mark = color_cells_with(&dot, 1, 1, CellGlyphs::Quadrants, Pooling::Marks)[0][0];
/// assert!(tint.fg[0] > 200 && tint.bg[0] > 200);
/// assert_eq!((mark.fg, mark.bg), ([255; 3], [0; 3]));
/// ```
pub fn color_cells_with(
    frame: &Raster,
    cols: usize,
    rows: usize,
    glyphs: CellGlyphs,
    pooling: Pooling,
) -> Vec<Vec<ColorCell>> {
    let (cols, rows) = (cols.max(1), rows.max(1));
    let (across, down) = glyphs.pixels();
    let (width, height) = (cols * across, rows * down);
    let means = averaged(frame, width, height, pooling);
    let mut out = Vec::with_capacity(rows);
    for row in 0..rows {
        let mut line = Vec::with_capacity(cols);
        for col in 0..cols {
            let mut pixels = [[0u32; 3]; 6];
            for (k, pixel) in pixels.iter_mut().enumerate().take(across * down) {
                let (x, y) = (col * across + k % across, row * down + k / across);
                *pixel = means[y * width + x];
            }
            line.push(split(&pixels[..across * down], glyphs));
        }
        out.push(line);
    }
    out
}

/// The colour of the frame under each of `width` x `height` pixels: the
/// mean, or with [`Pooling::Marks`] a mark's ink.
fn averaged(frame: &Raster, width: usize, height: usize, pooling: Pooling) -> Vec<[u32; 3]> {
    let source = frame.rgba8();
    let (sw, sh) = (source.width() as usize, source.height() as usize);
    let mut out = vec![[0u32; 3]; width * height];
    if sw == 0 || sh == 0 {
        return out;
    }
    let raw = source.as_raw();
    // Each result pixel covers the source pixels from `edge(i)` to
    // `edge(i + 1)`: at least one.
    let edges = |count: usize, size: usize| -> Vec<usize> {
        (0..=count).map(|i| i * size / count).collect()
    };
    let (xs, ys) = (edges(width, sw), edges(height, sh));
    for y in 0..height {
        let (y0, y1) = (ys[y].min(sh - 1), ys[y + 1].max(ys[y] + 1).min(sh));
        for x in 0..width {
            let (x0, x1) = (xs[x].min(sw - 1), xs[x + 1].max(xs[x] + 1).min(sw));
            let mut sum = [0u64; 3];
            for sy in y0..y1 {
                let row = &raw[(sy * sw + x0) * 4..(sy * sw + x1) * 4];
                for &[r, g, b, alpha] in row.as_chunks::<4>().0 {
                    // Over black: a transparent pixel adds nothing.
                    let alpha = u64::from(alpha);
                    sum[0] += u64::from(r) * alpha / 255;
                    sum[1] += u64::from(g) * alpha / 255;
                    sum[2] += u64::from(b) * alpha / 255;
                }
            }
            let count = ((y1 - y0) * (x1 - x0)).max(1) as u64;
            out[y * width + x] = [
                (sum[0] / count) as u32,
                (sum[1] / count) as u32,
                (sum[2] / count) as u32,
            ];
            if pooling == Pooling::Marks
                && let Some(ink) = mark(raw, sw, (x0, x1), (y0, y1))
            {
                out[y * width + x] = ink;
            }
        }
    }
    out
}

/// How far, in brightness (0 to 255), a pixel is from the ground to be
/// ink: a quarter of the range.
const INK: u32 = 64;

/// How near, in brightness, a pixel is to the ground to be ground.
const GROUND: u32 = 24;

/// The ink of a thin mark among the source pixels `xs` x `ys` of a frame
/// `sw` pixels wide: where more than half are within [`GROUND`] of their
/// median's brightness (a flat ground) and fewer than half are [`INK`]
/// or more from it, on one side (darker or lighter), the mean of those.
fn mark(
    raw: &[u8],
    sw: usize,
    (x0, x1): (usize, usize),
    (y0, y1): (usize, usize),
) -> Option<[u32; 3]> {
    let count = (y1 - y0) * (x1 - x0);
    if count < 2 {
        return None;
    }
    // Over black, as the mean is.
    let pixel = |sx: usize, sy: usize| -> [u32; 3] {
        let at = (sy * sw + sx) * 4;
        let alpha = u32::from(raw[at + 3]);
        [0, 1, 2].map(|c| u32::from(raw[at + c]) * alpha / 255)
    };
    let luma = |p: [u32; 3]| (299 * p[0] + 587 * p[1] + 114 * p[2]) / 1000;
    let pixels: Vec<([u32; 3], u32)> = (y0..y1)
        .flat_map(|sy| (x0..x1).map(move |sx| (sx, sy)))
        .map(|(sx, sy)| {
            let p = pixel(sx, sy);
            (p, luma(p))
        })
        .collect();
    let mut lumas: Vec<u32> = pixels.iter().map(|(_, l)| *l).collect();
    lumas.sort_unstable();
    let ground = lumas[count / 2];
    let flat = lumas
        .iter()
        .filter(|l| l.abs_diff(ground) <= GROUND)
        .count();
    if flat * 2 <= count {
        return None;
    }
    // The side the ink is on: the one farther from the ground.
    let (darkest, lightest) = (lumas[0], lumas[count - 1]);
    let dark = ground - darkest >= lightest - ground;
    let inked: Vec<[u32; 3]> = pixels
        .iter()
        .filter(|(_, l)| {
            if dark {
                *l + INK <= ground
            } else {
                *l >= ground + INK
            }
        })
        .map(|(p, _)| *p)
        .collect();
    if inked.is_empty() || inked.len() * 2 >= count {
        return None;
    }
    let n = inked.len() as u32;
    let mut sum = [0u32; 3];
    for p in &inked {
        for c in 0..3 {
            sum[c] += p[c];
        }
    }
    Some(sum.map(|s| s / n))
}

/// The best two colours for a cell's `pixels`: the character paints the
/// brighter group, and the darker one is the background.
fn split(pixels: &[[u32; 3]], glyphs: CellGlyphs) -> ColorCell {
    let luma = |p: &[u32; 3]| 299 * p[0] + 587 * p[1] + 114 * p[2];
    let mut order: Vec<usize> = (0..pixels.len()).collect();
    order.sort_by_key(|&i| luma(&pixels[i]));
    let mean = |members: &[usize]| -> [u32; 3] {
        let n = members.len().max(1) as u32;
        let mut sum = [0u32; 3];
        for &i in members {
            for c in 0..3 {
                sum[c] += pixels[i][c];
            }
        }
        [sum[0] / n, sum[1] / n, sum[2] / n]
    };
    let cost = |members: &[usize], mean: &[u32; 3]| -> u64 {
        members
            .iter()
            .map(|&i| {
                (0..3)
                    .map(|c| {
                        let d = i64::from(pixels[i][c]) - i64::from(mean[c]);
                        (d * d) as u64
                    })
                    .sum::<u64>()
            })
            .sum()
    };
    // One colour, or the darkest `k` against the rest, for each `k`.
    let whole = mean(&order);
    let mut best = (cost(&order, &whole), 0usize, whole, whole);
    for k in 1..order.len() {
        let (dark, light) = order.split_at(k);
        let (a, b) = (mean(dark), mean(light));
        let total = cost(dark, &a) + cost(light, &b);
        if total < best.0 {
            best = (total, k, a, b);
        }
    }
    let (_, k, dark, light) = best;
    let rgb = |c: [u32; 3]| {
        [
            c[0].min(255) as u8,
            c[1].min(255) as u8,
            c[2].min(255) as u8,
        ]
    };
    if k == 0 || dark == light {
        return ColorCell {
            glyph: ' ',
            fg: rgb(whole),
            bg: rgb(whole),
        };
    }
    // The lighter group is painted; the darker is the background.
    let mut mask = 0u8;
    for &i in &order[k..] {
        mask |= 1 << i;
    }
    ColorCell {
        glyph: glyphs.glyph(mask),
        fg: rgb(light),
        bg: rgb(dark),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3] + 'static) -> Raster {
        Raster::from_fn(width, height, move |x, y| {
            let [r, g, b] = pixel(x, y);
            [r, g, b, 255]
        })
    }

    #[test]
    fn a_cell_of_one_colour_is_a_space_on_it() {
        let cells = color_cells(
            &frame(16, 16, |_, _| [10, 20, 30]),
            4,
            2,
            CellGlyphs::Quadrants,
        );
        assert_eq!((cells.len(), cells[0].len()), (2, 4));
        for cell in cells.iter().flatten() {
            assert_eq!((cell.glyph, cell.bg), (' ', [10, 20, 30]));
        }
    }

    #[test]
    fn each_kind_of_glyph_draws_its_pixels() {
        // Top white, bottom black: a half block.
        let top = frame(4, 4, |_, y| if y < 2 { [255; 3] } else { [0; 3] });
        let cell = color_cells(&top, 1, 1, CellGlyphs::Half)[0][0];
        assert_eq!((cell.glyph, cell.fg, cell.bg), ('▀', [255; 3], [0; 3]));
        // The top left quarter white.
        let corner = frame(4, 4, |x, y| if x < 2 && y < 2 { [255; 3] } else { [0; 3] });
        assert_eq!(
            color_cells(&corner, 1, 1, CellGlyphs::Quadrants)[0][0].glyph,
            '▘'
        );
        // The middle row white: sextant pixels 3 and 4 (U+1FB0B).
        let middle = frame(2, 3, |_, y| if y == 1 { [255; 3] } else { [0; 3] });
        assert_eq!(
            color_cells(&middle, 1, 1, CellGlyphs::Sextants)[0][0].glyph,
            '\u{1FB0B}'
        );
        // The first and the last sextant, and the two that are half blocks.
        assert_eq!(CellGlyphs::Sextants.glyph(1), '\u{1FB00}');
        assert_eq!(CellGlyphs::Sextants.glyph(62), '\u{1FB3B}');
        assert_eq!(CellGlyphs::Sextants.glyph(20), '\u{1FB13}');
        assert_eq!(CellGlyphs::Sextants.glyph(22), '\u{1FB14}');
        assert_eq!(CellGlyphs::Sextants.glyph(43), '\u{1FB28}');
        assert_eq!(
            (
                CellGlyphs::Sextants.glyph(21),
                CellGlyphs::Sextants.glyph(42)
            ),
            ('▌', '▐')
        );
    }

    #[test]
    fn pixels_are_averaged_not_sampled() {
        // A one-pixel black line on white, eight pixels a cell: a tint of
        // the whole cell, not a black cell or a white one.
        let lined = frame(8, 8, |_, y| if y == 3 { [0; 3] } else { [255; 3] });
        let cell = color_cells(&lined, 1, 1, CellGlyphs::Half)[0][0];
        assert_eq!(cell.glyph, '▄');
        assert_eq!((cell.fg, cell.bg), ([255; 3], [191; 3]));
    }

    #[test]
    fn marks_keep_thin_ink_on_a_flat_ground_and_nothing_else() {
        // A one-pixel black line on white: its ink, not a tint.
        let lined = frame(8, 8, |_, y| if y == 3 { [0; 3] } else { [255; 3] });
        let cell = color_cells_with(&lined, 1, 1, CellGlyphs::Half, Pooling::Marks)[0][0];
        assert_eq!((cell.glyph, cell.fg, cell.bg), ('▄', [255; 3], [0; 3]));
        // A light mark on a dark ground too: a lit dot.
        let dot = frame(8, 8, |x, y| {
            if x == 2 && y == 2 {
                [240, 200, 0]
            } else {
                [10; 3]
            }
        });
        let cell = color_cells_with(&dot, 1, 1, CellGlyphs::Half, Pooling::Marks)[0][0];
        assert_eq!((cell.fg, cell.bg), ([240, 200, 0], [10; 3]));
        // A faint line (less than a quarter of the range off the ground)
        // is no mark: the mean, as before.
        let faint = frame(8, 8, |_, y| if y == 3 { [200; 3] } else { [255; 3] });
        assert_eq!(
            color_cells_with(&faint, 1, 1, CellGlyphs::Half, Pooling::Marks),
            color_cells(&faint, 1, 1, CellGlyphs::Half)
        );
        // Half ink, half ground is an edge, not a mark; nor is a ground
        // that is not flat (a picture's noise): both keep the mean.
        let edge = frame(8, 8, |x, _| if x < 4 { [0; 3] } else { [255; 3] });
        assert_eq!(
            color_cells_with(&edge, 1, 1, CellGlyphs::Half, Pooling::Marks),
            color_cells(&edge, 1, 1, CellGlyphs::Half)
        );
        let noise = frame(8, 8, |x, y| {
            let v = ((x * 37 + y * 91) % 256) as u8;
            [v, v, v]
        });
        assert_eq!(
            color_cells_with(&noise, 1, 1, CellGlyphs::Quadrants, Pooling::Marks),
            color_cells(&noise, 1, 1, CellGlyphs::Quadrants)
        );
        // `Mean` is `color_cells`.
        assert_eq!(
            color_cells_with(&lined, 1, 1, CellGlyphs::Half, Pooling::Mean),
            color_cells(&lined, 1, 1, CellGlyphs::Half)
        );
    }

    #[test]
    fn names_read_back_and_sizes_are_never_zero() {
        for glyphs in [
            CellGlyphs::Half,
            CellGlyphs::Quadrants,
            CellGlyphs::Sextants,
        ] {
            assert_eq!(CellGlyphs::parse(glyphs.name()), Some(glyphs));
        }
        assert_eq!(CellGlyphs::parse("octants"), None);
        let empty = Raster::filled(1, 1, [0, 0, 0, 0]);
        assert_eq!(color_cells(&empty, 0, 0, CellGlyphs::Sextants).len(), 1);
    }
}
