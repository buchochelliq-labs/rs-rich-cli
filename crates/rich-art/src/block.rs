//! Images rendered as half-blocks — full colour, twice the vertical resolution.
//!
//! [`AsciiArt`](crate::ascii::AsciiArt) maps each pixel to a character from a
//! ramp, which is the right answer for line art and the wrong one for anything
//! photographic: a dark pixel becomes a space, so the picture arrives full of
//! holes and its shape is unreadable.
//!
//! This renders every cell as `▀` (upper half block) with the **foreground**
//! set to the upper pixel and the **background** to the lower one. Two
//! consequences follow:
//!
//! * Every cell is fully painted, so there are no gaps.
//! * A terminal cell is roughly twice as tall as it is wide, so packing two
//!   pixel rows into one character row makes the aspect ratio come out right
//!   *and* doubles the vertical detail — a ramp renderer has to throw half the
//!   rows away to avoid a stretched image.
//!
//! Truecolour preserves the most detail; 256/16-colour terminals quantize the
//! colors with reduced fidelity. With colour off
//! there is nothing to see, so callers should fall back to `AsciiArt` there.

use crate::{ColorDistance, Dither, ImageColorMode, image_color::preprocess};
use image::{DynamicImage, GenericImageView, imageops::FilterType};
use rich::color::Color;
use rich::console::{Console, ConsoleOptions};
use rich::protocol::Renderable;
use rich::segment::Segment;
use rich::style::Style;

/// The glyph: the top half is painted in the foreground colour, the bottom
/// half is left as background.
const UPPER_HALF: &str = "\u{2580}";
const LOWER_HALF: &str = "\u{2584}";

/// An image drawn with half-block characters.
///
/// ```
/// use rich::Console;
/// use rich_art::{BlockArt, Raster};
///
/// let red = Raster::filled(8, 8, [220, 40, 40, 255]);
/// let console = Console::builder().width(8).build();
/// let text = console.render_to_string(&BlockArt::new(red).width(8));
/// assert!(text.contains('▀'));
/// ```
#[must_use = "builder methods return a new value; it does nothing until it is rendered or used"]
pub struct BlockArt {
    image: std::sync::Arc<DynamicImage>,
    width: Option<usize>,
    height: Option<usize>,
    color_mode: ImageColorMode,
    dither: Dither,
    distance: ColorDistance,
    transparent: bool,
}

/// Its size and options, not its pixels.
impl std::fmt::Debug for BlockArt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockArt")
            .field("size", &(self.image.width(), self.image.height()))
            .field("width", &self.width)
            .field("height", &self.height)
            .field("color_mode", &self.color_mode)
            .field("dither", &self.dither)
            .field("distance", &self.distance)
            .field("transparent", &self.transparent)
            .finish()
    }
}

impl BlockArt {
    /// Half-block art of `image`, at the width it is rendered to.
    pub fn new(image: crate::Raster) -> Self {
        Self::from_shared(image.into_shared())
    }

    /// Decode an image from bytes (PNG, JPEG, GIF, WebP, and AVIF with the
    /// `avif` feature; an animation's first frame), within the default
    /// [`DecodeLimits`](crate::decode::DecodeLimits).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, crate::decode::DecodeError> {
        Ok(Self::from_shared(crate::decode::decode_default(bytes)?))
    }

    /// Decode an image from a file, within the default
    /// [`DecodeLimits`](crate::decode::DecodeLimits).
    pub fn from_path(
        path: impl AsRef<std::path::Path>,
    ) -> Result<Self, crate::decode::DecodeError> {
        Ok(Self::from_shared(crate::decode::open_default(path)?))
    }

    pub(crate) fn from_shared(image: std::sync::Arc<DynamicImage>) -> Self {
        Self {
            image,
            width: None,
            height: None,
            color_mode: ImageColorMode::default(),
            dither: Dither::default(),
            distance: ColorDistance::default(),
            transparent: false,
        }
    }

    pub(crate) fn color_processing(
        mut self,
        mode: ImageColorMode,
        dither: Dither,
        distance: ColorDistance,
    ) -> Self {
        self.color_mode = mode;
        self.dither = dither;
        self.distance = distance;
        self
    }

    /// Leave cells whose pixels are under half opacity unpainted, so the
    /// terminal's own background shows through, instead of compositing them
    /// onto black. Used by [`ImageBackground::TerminalDefault`](crate::ImageBackground).
    pub(crate) fn keep_transparency(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// Render into this many columns instead of the console's width.
    pub fn width(mut self, width: usize) -> Self {
        self.width = Some(width);
        self
    }

    /// Cap the number of character rows. The image keeps its aspect ratio, so
    /// this effectively caps the width too — useful when a picture would
    /// otherwise push everything else off the screen.
    pub fn height(mut self, rows: usize) -> Self {
        self.height = Some(rows);
        self
    }

    /// Columns and character rows for the available width.
    #[cfg(any(feature = "animation", test))]
    pub(crate) fn grid(&self, available: usize) -> (usize, usize) {
        self.grid_within(available, None)
    }

    /// The grid with derived rows also capped by `max_rows`, and the whole
    /// of it by [`MAX_CELLS`](crate::image_art::MAX_CELLS).
    fn grid_within(&self, available: usize, max_rows: Option<usize>) -> (usize, usize) {
        let (iw, ih) = self.image.dimensions();
        if iw == 0 || ih == 0 {
            return (1, 1);
        }
        let mut columns = self.width.unwrap_or(available).max(1);
        // Two pixel rows per character row, hence the halving; the cell aspect
        // is already accounted for by that pairing.
        let mut rows = (((ih as f64 * columns as f64) / iw as f64) / 2.0).round() as usize;
        rows = rows.max(1);

        if let Some(cap) = self.height
            && rows > cap.max(1)
        {
            // Scale the width down to keep the aspect ratio rather than
            // squashing the image into the cap.
            let factor = cap.max(1) as f64 / rows as f64;
            columns = ((columns as f64 * factor).round() as usize).max(1);
            rows = cap.max(1);
        }
        crate::image_art::bound_grid(columns, rows, true, max_rows)
    }

    /// The rendered rows as `(upper, lower)` colour pairs. A half is `None`
    /// only when transparency is kept and that pixel is under half opacity.
    fn cells(
        &self,
        available: usize,
        max_rows: Option<usize>,
    ) -> Vec<Vec<(Option<Color>, Option<Color>)>> {
        let (columns, rows) = self.grid_within(available, max_rows);
        let mut scaled = self
            .image
            .resize_exact(columns as u32, (rows * 2) as u32, FilterType::Triangle)
            .to_rgba8();
        let clear = crate::image_art::clear_mask(&mut scaled, self.transparent);
        let indices = preprocess(
            &mut scaled,
            self.color_mode,
            self.dither,
            self.distance,
            clear.as_deref(),
        );

        (0..rows)
            .map(|row| {
                (0..columns)
                    .map(|col| {
                        let sample = |y: u32| {
                            let y = y.min(scaled.height() - 1);
                            let i = y as usize * columns + col;
                            if clear.as_ref().is_some_and(|clear| clear[i]) {
                                return None;
                            }
                            if let Some(indices) = &indices {
                                return Some(Color::from_ansi(indices[i]));
                            }
                            let [r, g, b, a] = scaled.get_pixel(col as u32, y).0;
                            if clear.is_some() {
                                // Kept transparency: an opaque-enough pixel
                                // shows its own colour, not a darkened one.
                                return Some(Color::from_rgb(r, g, b));
                            }
                            // Composite onto black so transparency reads as
                            // empty rather than as an opaque colour.
                            let f = f32::from(a) / 255.0;
                            Some(Color::from_rgb(
                                (f32::from(r) * f) as u8,
                                (f32::from(g) * f) as u8,
                                (f32::from(b) * f) as u8,
                            ))
                        };
                        (sample((row * 2) as u32), sample((row * 2 + 1) as u32))
                    })
                    .collect()
            })
            .collect()
    }
}

impl Renderable for BlockArt {
    fn rich_render(&self, _console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let rows = self.cells(options.max_width, options.height);
        let mut segments = Vec::new();
        let last = rows.len().saturating_sub(1);
        for (index, row) in rows.iter().enumerate() {
            for (upper, lower) in row {
                segments.push(match (upper, lower) {
                    (Some(upper), Some(lower)) => Segment::new(
                        UPPER_HALF.to_string(),
                        Some(
                            Style::new()
                                .with_color(upper.clone())
                                .with_bgcolor(lower.clone()),
                        ),
                    ),
                    (Some(upper), None) => Segment::new(
                        UPPER_HALF.to_string(),
                        Some(Style::new().with_color(upper.clone())),
                    ),
                    (None, Some(lower)) => Segment::new(
                        LOWER_HALF.to_string(),
                        Some(Style::new().with_color(lower.clone())),
                    ),
                    (None, None) => Segment::new(" ", None),
                });
            }
            if index != last {
                segments.push(Segment::line());
            }
        }
        segments
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use rich::color::ColorSystem;

    fn image_of(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> DynamicImage {
        let mut img = RgbImage::new(w, h);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = Rgb(f(x, y));
        }
        DynamicImage::ImageRgb8(img)
    }

    #[test]
    fn two_pixel_rows_collapse_into_one_character_row() {
        // 8 wide, 8 tall -> 8 columns, 4 character rows.
        let art = BlockArt::new(crate::Raster::from_dynamic(image_of(8, 8, |_, _| {
            [10, 20, 30]
        })))
        .width(8);
        assert_eq!(art.grid(80), (8, 4));
    }

    #[test]
    fn every_cell_is_painted_with_both_colours() {
        // Top half red, bottom half blue: each cell should carry one as the
        // foreground and the other as the background, with no gaps.
        let art = BlockArt::new(crate::Raster::from_dynamic(image_of(4, 4, |_, y| {
            if y < 2 { [255, 0, 0] } else { [0, 0, 255] }
        })))
        .width(4);
        let rows = art.cells(80, None);
        assert_eq!(rows.len(), 2);
        // The first character row covers the two red pixel rows.
        for (upper, lower) in &rows[0] {
            assert_eq!(*upper, Some(Color::from_rgb(255, 0, 0)));
            assert_eq!(*lower, Some(Color::from_rgb(255, 0, 0)));
        }
        for (upper, lower) in &rows[1] {
            assert_eq!(*upper, Some(Color::from_rgb(0, 0, 255)));
            assert_eq!(*lower, Some(Color::from_rgb(0, 0, 255)));
        }
    }

    #[test]
    fn a_height_cap_preserves_the_aspect_ratio() {
        // A tall image capped to 4 rows must lose width too, not squash.
        let art = BlockArt::new(crate::Raster::from_dynamic(image_of(40, 200, |_, _| {
            [1, 2, 3]
        })))
        .width(40)
        .height(4);
        let (columns, rows) = art.grid(80);
        assert_eq!(rows, 4);
        assert!(
            columns < 40,
            "width should shrink with the cap, got {columns}"
        );
    }

    #[test]
    fn renders_with_a_background_colour_per_cell() {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(4)
            .no_color(false)
            .build();
        let art = BlockArt::new(crate::Raster::from_dynamic(image_of(2, 2, |_, y| {
            if y == 0 { [255, 0, 0] } else { [0, 0, 255] }
        })))
        .width(2);
        let out = console.render_to_string(&art);
        assert!(
            out.contains('\u{2580}'),
            "expected half blocks, got:\n{out}"
        );
        // Truecolour foreground (38;2) and background (48;2) both present.
        assert!(
            out.contains("38;2;255;0;0"),
            "expected a red fg, got:\n{out}"
        );
        assert!(
            out.contains("48;2;0;0;255"),
            "expected a blue bg, got:\n{out}"
        );
    }
}
