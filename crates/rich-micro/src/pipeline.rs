//! The image and animation pipeline (#571, #572): from any picture to the
//! images a package holds, fitted to its cells.
//!
//! A source image (PNG, APNG, GIF, JPEG or WebP) is decoded under hard limits
//! (the authoring profile: at most 33.5 megapixels, [`MAX_SOURCE_DIMENSION`]
//! a side, [`MAX_SOURCE_BYTES`] of file), one frame at a time: each frame
//! is fitted as it arrives, so an animation is never held at its source
//! size, and the frame budget applies to the fitted frames. Every frame
//! goes through the same steps, all of them `rich-art`'s
//! image code: the adjustments (brightness, contrast, gamma, grayscale),
//! fitting to exactly `cols × cell width` by `rows × cell height` pixels
//! (contain, cover with an anchor, or stretch), an optional unsharp mask,
//! transparency (kept, cut at a threshold, flattened onto a colour, or made
//! from a key colour), and optionally a reduced palette with dithering. An
//! animation is then deduplicated and rate-limited.
//!
//! [`Pipeline::process_package_bytes`] is the other way in, for an image
//! read from a package (intuiTUIve's sprites): it decodes only the formats a
//! package may hold, under the package profile of [`PackageLimits`].
//!
//! The result, [`Processed`], is what a package stores ([`crate::create`]),
//! and what [`preview`](Processed::preview) shows magnified: the asset at
//! the cell size it will be drawn at, one image pixel per half-block.
//!
//! ```
//! use rich_art::Raster;
//! use rich_micro::pipeline::Pipeline;
//! use rich_micro::CellSize;
//!
//! let source = Raster::filled(64, 64, [0, 160, 0, 255]);
//! let processed = Pipeline::new(CellSize::default()).process_image(&source);
//! // 2x1 cells of 8x16 pixels: a 16x16 image.
//! assert_eq!(processed.still().dimensions(), (16, 16));
//! assert!(!processed.animated());
//! ```

use image::RgbaImage;
use rich::{Console, ConsoleOptions, Renderable, Segment};
use rich_art::graphics::{
    AnimationFrame, CellPixels, FrameBudget, adjust, encode_gif, encode_png, fill_pixels,
    reduce_colors, resample, sharpen, threshold_alpha,
};
use rich_art::{
    BlockArt, ColorDistance, Dither, ImageAnchor, ImageColorMode, ImageFit, ImageTransforms, Raster,
};

use crate::error::{ImageError, LimitKind, MicroError};
use crate::limits::PackageLimits;
use crate::model::{CellSize, ImageFormat};

/// The largest source file [`Pipeline::process_bytes`] reads: authoring
/// inputs may be much larger than a package's images.
pub const MAX_SOURCE_BYTES: usize = 32 << 20;
/// The largest source image side, in pixels. A source also has at most
/// rs-rich-art's default pixel cap,
/// [`DecodeLimits::DEFAULT_MAX_PIXELS`](rich_art::decode::DecodeLimits::DEFAULT_MAX_PIXELS)
/// (33.5 megapixels): 8,192 × 4,096 fits, 8,192 × 8,192 does not.
pub const MAX_SOURCE_DIMENSION: u32 = 8192;

/// What happens to transparency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Transparency {
    /// Keep the alpha channel as it is (soft edges stay soft in the PNG;
    /// the GIF animation still cuts at half).
    Keep,
    /// Every pixel opaque or transparent, cut at this alpha (the default,
    /// 128): what GIF and most terminal protocols draw.
    Threshold(u8),
    /// Composite onto this colour: no transparency left.
    Flatten([u8; 3]),
    /// Pixels within a small distance of this colour become transparent
    /// (for sources with a plain background and no alpha), then cut at half.
    Key([u8; 3]),
}

impl Default for Transparency {
    fn default() -> Self {
        Transparency::Threshold(128)
    }
}

/// How far (per channel) a pixel may be from [`Transparency::Key`] and
/// still count as the key.
const KEY_TOLERANCE: u8 = 24;

/// The pipeline's settings. [`Pipeline::new`] gives the defaults: contain,
/// no adjustment, no sharpening, alpha cut at half, true colour, frames at
/// most 25 a second.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Pipeline {
    /// The asset's size in cells.
    pub size: CellSize,
    /// Pixels per cell the images are made for. The default, 8×16, is the
    /// size terminals draw at when they do not say; a package made for it
    /// is scaled by the terminal (or the cache) for other cell sizes.
    pub cell: CellPixels,
    /// How the image is fitted to the asset's cells.
    pub fit: ImageFit,
    /// What [`ImageFit::Cover`] keeps.
    pub anchor: ImageAnchor,
    /// Brightness, contrast, gamma, grayscale, rotation and flips, applied
    /// before fitting.
    pub transforms: ImageTransforms,
    /// An unsharp mask of this radius in pixels, after fitting.
    pub sharpen: Option<f32>,
    /// What happens to transparent pixels.
    pub transparency: Transparency,
    /// A reduced palette (with `dither`), for assets that should look the
    /// same in 256 or 16 colours.
    pub colors: ImageColorMode,
    /// How the reduced palette is dithered.
    pub dither: Dither,
    /// Frames kept, their decoded size, and the shortest frame time.
    pub budget: FrameBudget,
}

impl Default for Pipeline {
    /// [`Pipeline::new`] for the default size, 2×1.
    fn default() -> Self {
        Pipeline::new(CellSize::default())
    }
}

impl Pipeline {
    /// A pipeline for an asset of `size`, with the defaults.
    pub fn new(size: CellSize) -> Pipeline {
        Pipeline {
            size,
            cell: CellPixels::DEFAULT,
            fit: ImageFit::Contain,
            anchor: ImageAnchor::Center,
            transforms: ImageTransforms::default(),
            sharpen: None,
            transparency: Transparency::default(),
            colors: ImageColorMode::TrueColor,
            dither: Dither::None,
            budget: FrameBudget::default().max_bytes(256 << 20).max_frames(240),
        }
    }

    /// Set the `size` field.
    #[must_use]
    pub fn size(mut self, size: CellSize) -> Self {
        self.size = size;
        self
    }

    /// Set the `cell` field.
    #[must_use]
    pub fn cell(mut self, cell: CellPixels) -> Self {
        self.cell = cell;
        self
    }

    /// Set the `fit` field.
    #[must_use]
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }

    /// Set the `anchor` field.
    #[must_use]
    pub fn anchor(mut self, anchor: ImageAnchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// Set the `transforms` field.
    #[must_use]
    pub fn transforms(mut self, transforms: ImageTransforms) -> Self {
        self.transforms = transforms;
        self
    }

    /// Set the `sharpen` field.
    #[must_use]
    pub fn sharpen(mut self, sharpen: Option<f32>) -> Self {
        self.sharpen = sharpen;
        self
    }

    /// Set the `transparency` field.
    #[must_use]
    pub fn transparency(mut self, transparency: Transparency) -> Self {
        self.transparency = transparency;
        self
    }

    /// Set the `colors` field.
    #[must_use]
    pub fn colors(mut self, colors: ImageColorMode) -> Self {
        self.colors = colors;
        self
    }

    /// Set the `dither` field.
    #[must_use]
    pub fn dither(mut self, dither: Dither) -> Self {
        self.dither = dither;
        self
    }

    /// Set the `budget` field.
    #[must_use]
    pub fn budget(mut self, budget: FrameBudget) -> Self {
        self.budget = budget;
        self
    }

    /// The canvas every frame is fitted to, in pixels.
    pub fn canvas(&self) -> (u32, u32) {
        self.cell.span(self.size.cols(), self.size.rows())
    }

    /// Check the settings: adjustments in range and a positive sharpening
    /// radius.
    pub fn validate(&self) -> Result<(), MicroError> {
        if !self.transforms.adjustments_valid() {
            return Err(MicroError::image(
                "",
                ImageError::InvalidSettings(
                    "brightness and contrast must be finite and not negative, gamma finite and \
                     positive"
                        .into(),
                ),
            ));
        }
        if let Some(sigma) = self.sharpen
            && (!sigma.is_finite() || sigma <= 0.0 || sigma > 10.0)
        {
            return Err(MicroError::image(
                "",
                ImageError::InvalidSettings(format!(
                    "sharpen radius {sigma} is not between 0 and 10 pixels"
                )),
            ));
        }
        Ok(())
    }

    /// Decode `bytes` (PNG, APNG, GIF, JPEG or WebP, or another format
    /// rs-rich-art's decoder reads) and run every frame through the
    /// pipeline, fitting each one as it is decoded. A still source gives one
    /// frame. The first [`FrameBudget::max_frames`] frames are read; the
    /// fitted frames together may take [`FrameBudget::max_bytes`].
    pub fn process_bytes(&self, bytes: &[u8]) -> Result<Processed, MicroError> {
        self.validate()?;
        if bytes.len() > MAX_SOURCE_BYTES {
            return Err(MicroError::limit(
                "the source image",
                LimitKind::SourceBytes,
                Some(bytes.len() as u64),
                MAX_SOURCE_BYTES as u64,
            ));
        }
        let limits = rich_art::decode::DecodeLimits::default();
        let bad = |e: rich_art::decode::DecodeError| MicroError::image("", ImageError::Decode(e));
        if !animation_format(bytes) {
            // A still picture in any format the decoder reads (JPEG).
            let image = rich_art::decode::decode_with(bytes, &limits).map_err(bad)?;
            source_size(image.width(), image.height())?;
            return Ok(self.process_image(&image));
        }
        let frames = rich_art::graphics::decode_frames(bytes, &limits).map_err(bad)?;
        let (width, height) = frames.canvas();
        source_size(width, height)?;
        let mut fitted = Vec::new();
        let mut used = 0usize;
        for frame in frames.take(self.budget.max_frames.max(1)) {
            let frame = frame.map_err(bad)?;
            let image = self.frame(&frame.image);
            used = used.saturating_add(image.rgba().len());
            if used > self.budget.max_bytes {
                return Err(MicroError::limit(
                    "the source image",
                    LimitKind::FittedBytes,
                    None,
                    self.budget.max_bytes as u64,
                ));
            }
            fitted.push(AnimationFrame {
                image,
                delay: frame.delay,
            });
        }
        if fitted.is_empty() {
            return Err(MicroError::image("", ImageError::NoFrames));
        }
        Ok(self.resampled(fitted))
    }

    /// Decode an image read from a package (see
    /// [`MicroAsset::read_variant`](crate::MicroAsset::read_variant)) and
    /// run it through the pipeline. Only PNG, APNG, GIF and WebP are read,
    /// as a package may hold, after its header is checked against `limits`,
    /// and the decode runs under their package profile
    /// ([`PackageLimits::decode_limits`]), not the authoring limits of
    /// [`process_bytes`](Self::process_bytes).
    pub fn process_package_bytes(
        &self,
        bytes: &[u8],
        limits: &PackageLimits,
    ) -> Result<Processed, MicroError> {
        self.validate()?;
        let frames = crate::image::decode_package(bytes, limits, self.budget)?;
        Ok(self.process_frames(&frames))
    }

    /// Run decoded frames through the pipeline.
    pub fn process_frames(&self, frames: &[AnimationFrame]) -> Processed {
        let fitted: Vec<AnimationFrame> = frames
            .iter()
            .take(self.budget.max_frames.max(1))
            .map(|frame| AnimationFrame {
                image: self.frame(&frame.image),
                delay: frame.delay,
            })
            .collect();
        self.resampled(fitted)
    }

    /// Fitted frames deduplicated and rate-limited.
    fn resampled(&self, fitted: Vec<AnimationFrame>) -> Processed {
        let (width, height) = self.canvas();
        // Already at the canvas size: this only deduplicates and
        // rate-limits.
        let frames = if fitted.len() > 1 {
            resample(&fitted, width, height, self.budget)
        } else {
            fitted
        };
        Processed {
            frames,
            size: self.size,
            cell: self.cell,
        }
    }

    /// Run one still image through the pipeline.
    pub fn process_image(&self, image: &Raster) -> Processed {
        Processed {
            frames: vec![AnimationFrame {
                image: self.frame(image),
                delay: std::time::Duration::from_millis(100),
            }],
            size: self.size,
            cell: self.cell,
        }
    }

    /// One frame: adjust, fit, sharpen, transparency, palette.
    fn frame(&self, image: &Raster) -> Raster {
        let adjusted = if self.transforms == ImageTransforms::default() {
            image.clone()
        } else {
            adjust(image, self.transforms)
        };
        let adjusted = match self.transparency {
            Transparency::Key(key) => Raster::from(key_out(&adjusted.to_rgba_image(), key)),
            _ => adjusted,
        };
        let (width, height) = self.canvas();
        let mut fitted = fill_pixels(&adjusted, width, height, self.fit, self.anchor);
        if let Some(sigma) = self.sharpen {
            fitted = sharpen(&fitted, sigma, 1);
        }
        match self.transparency {
            Transparency::Keep => {}
            Transparency::Threshold(cutoff) => threshold_alpha(&mut fitted, cutoff),
            Transparency::Key(_) => threshold_alpha(&mut fitted, 128),
            Transparency::Flatten(background) => {
                let mut rgba = RgbaImage::from(fitted);
                flatten(&mut rgba, background);
                fitted = Raster::from(rgba);
            }
        }
        reduce_colors(&mut fitted, self.colors, self.dither, ColorDistance::Rgb);
        fitted
    }
}

/// Whether `bytes` are a format rs-rich-art decodes frame by frame: GIF,
/// PNG (and APNG) or WebP.
fn animation_format(bytes: &[u8]) -> bool {
    let webp = bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP";
    bytes.starts_with(b"GIF8") || bytes.starts_with(b"\x89PNG\r\n\x1a\n") || webp
}

/// A source's size, checked against [`MAX_SOURCE_DIMENSION`].
fn source_size(width: u32, height: u32) -> Result<(), MicroError> {
    if width > MAX_SOURCE_DIMENSION || height > MAX_SOURCE_DIMENSION {
        return Err(MicroError::limit(
            "the source image",
            LimitKind::SourceDimension,
            Some(u64::from(width.max(height))),
            u64::from(MAX_SOURCE_DIMENSION),
        ));
    }
    Ok(())
}

/// Pixels close to `key` made transparent.
fn key_out(image: &RgbaImage, key: [u8; 3]) -> RgbaImage {
    let mut out = image.clone();
    for pixel in out.pixels_mut() {
        let near = (0..3).all(|c| pixel.0[c].abs_diff(key[c]) <= KEY_TOLERANCE);
        if near {
            pixel.0 = [0, 0, 0, 0];
        }
    }
    out
}

/// Composite onto `background`: every pixel opaque.
fn flatten(image: &mut RgbaImage, background: [u8; 3]) {
    for pixel in image.pixels_mut() {
        composite(&mut pixel.0, background);
    }
}

/// One RGBA pixel over an opaque `under`: opaque.
fn composite(pixel: &mut [u8; 4], under: [u8; 3]) {
    let alpha = u32::from(pixel[3]);
    for (channel, under) in pixel.iter_mut().zip(under) {
        *channel =
            ((u32::from(*channel) * alpha + u32::from(under) * (255 - alpha) + 127) / 255) as u8;
    }
    pixel[3] = 255;
}

/// What the pipeline made: frames of exactly the asset's canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Processed {
    /// The frames, one for a still image.
    pub frames: Vec<AnimationFrame>,
    /// The asset's size in cells.
    pub size: CellSize,
    /// The cell size in pixels the frames are made for.
    pub cell: CellPixels,
}

impl Processed {
    /// Whether it moves.
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// The still image: the first frame.
    pub fn still(&self) -> &Raster {
        &self.frames[0].image
    }

    /// The still image as PNG bytes.
    pub fn png(&self) -> Result<Vec<u8>, MicroError> {
        encode_png(self.still())
            .ok_or_else(|| MicroError::image("", ImageError::Encode(ImageFormat::Png)))
    }

    /// The animation as a looping GIF, when there is one.
    pub fn gif(&self) -> Result<Option<Vec<u8>>, MicroError> {
        if !self.animated() {
            return Ok(None);
        }
        encode_gif(&self.frames)
            .map(Some)
            .ok_or_else(|| MicroError::image("", ImageError::Encode(ImageFormat::Gif)))
    }

    /// The still image magnified: one image pixel per half-block cell, so a
    /// 16×16 asset is 16 columns by 8 rows. Needs a colour terminal to show
    /// anything but blocks.
    pub fn preview(&self) -> Magnified {
        Magnified::new(self.still().clone())
    }
}

/// A fitted image drawn one pixel per half-block: see
/// [`Processed::preview`].
#[derive(Clone, Debug)]
pub struct Magnified(Raster);

impl Magnified {
    /// `raster`, magnified.
    pub fn new(raster: Raster) -> Self {
        Magnified(raster)
    }

    /// The image it draws.
    pub fn raster(&self) -> &Raster {
        &self.0
    }

    /// Columns it takes: one per pixel.
    pub fn cols(&self) -> usize {
        self.0.width() as usize
    }
}

impl Renderable for Magnified {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        // Transparent pixels over a two-tone checkerboard, as image editors
        // show them, so the asset's outline is visible on any background.
        let mut board = self.0.to_rgba_image();
        for (x, y, pixel) in board.enumerate_pixels_mut() {
            let under: [u8; 3] = if (x / 2 + y / 2) % 2 == 0 {
                [52, 52, 52]
            } else {
                [36, 36, 36]
            };
            composite(&mut pixel.0, under);
        }
        BlockArt::new(Raster::from(board))
            .width(self.cols().min(options.max_width))
            .rich_render(console, options)
    }

    fn measure(&self, _console: &Console, options: &ConsoleOptions) -> rich::measure::Measurement {
        let cols = self.cols().min(options.max_width);
        rich::measure::Measurement::new(cols, cols)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba};
    use std::time::Duration;

    fn frame(color: [u8; 4], ms: u64) -> AnimationFrame {
        AnimationFrame {
            image: Raster::filled(32, 32, color),
            delay: Duration::from_millis(ms),
        }
    }

    #[test]
    fn fits_every_frame_to_the_canvas_and_dedupes() {
        let pipeline = Pipeline::new(CellSize::default());
        let out = pipeline.process_frames(&[
            frame([255, 0, 0, 255], 100),
            frame([255, 0, 0, 255], 100),
            frame([0, 0, 255, 255], 100),
        ]);
        assert_eq!(out.frames.len(), 2);
        assert_eq!(out.frames[0].delay, Duration::from_millis(200));
        assert!(out.frames.iter().all(|f| f.image.dimensions() == (16, 16)));
        let gif = out.gif().unwrap().unwrap();
        assert!(gif.starts_with(b"GIF89a"));
        let one = Pipeline::new(CellSize::new(1, 1).unwrap()).process_frames(&[frame([1; 4], 1)]);
        assert_eq!(one.still().dimensions(), (8, 16));
    }

    #[test]
    fn transparency_modes() {
        let mut source = RgbaImage::from_pixel(16, 16, Rgba([255, 255, 255, 255]));
        source.put_pixel(8, 8, Rgba([200, 0, 0, 255]));
        let source = Raster::from(DynamicImage::ImageRgba8(source));
        let mut pipeline = Pipeline::new(CellSize::default());
        pipeline.transparency = Transparency::Key([255, 255, 255]);
        let keyed = pipeline.process_image(&source);
        assert_eq!(keyed.still().pixel(0, 0).unwrap()[3], 0);
        assert_eq!(keyed.still().pixel(8, 8), Some([200, 0, 0, 255]));
        pipeline.transparency = Transparency::Flatten([0, 0, 0]);
        let half = Raster::filled(16, 16, [255, 0, 0, 128]);
        let flat = pipeline.process_image(&half);
        assert_eq!(flat.still().pixel(3, 3).unwrap()[3], 255);
        assert!(flat.still().pixel(3, 3).unwrap()[0] < 200);
    }

    #[test]
    fn decodes_png_and_rejects_nonsense() {
        let png = encode_png(&Raster::filled(40, 20, [0, 200, 0, 255])).unwrap();
        let mut pipeline = Pipeline::new(CellSize::default());
        pipeline.fit = ImageFit::Cover;
        pipeline.sharpen = Some(0.8);
        pipeline.transforms.contrast = 1.2;
        let out = pipeline.process_bytes(&png).unwrap();
        assert_eq!(out.still().dimensions(), (16, 16));
        assert!(out.still().rgba().chunks(4).all(|p| p[3] == 255));
        assert!(pipeline.process_bytes(b"not an image").is_err());
        pipeline.sharpen = Some(-1.0);
        assert!(pipeline.process_bytes(&png).is_err());
    }

    #[test]
    fn decodes_webp_stills_and_animations() {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../rich-art/tests/fixtures/");
        let pipeline = Pipeline::new(CellSize::default());
        let animated = std::fs::read(format!("{fixtures}ball-animated.webp")).unwrap();
        assert!(pipeline.process_bytes(&animated).unwrap().animated());
        let still = std::fs::read(format!("{fixtures}ball.webp")).unwrap();
        let out = pipeline.process_bytes(&still).unwrap();
        assert!(!out.animated());
        assert_eq!(out.still().dimensions(), (16, 16));
    }

    #[test]
    fn animations_are_fitted_frame_by_frame_under_the_budget() {
        // Ten 512x512 frames take 10 MiB at their source size, far over this
        // budget; fitted to 16x16 they take 10 KiB, which fits.
        let frames: Vec<AnimationFrame> = (0..10u8)
            .map(|i| AnimationFrame {
                image: Raster::filled(512, 512, [i * 20, 0, 0, 255]),
                delay: Duration::from_millis(100),
            })
            .collect();
        let gif = encode_gif(&frames).unwrap();
        let mut pipeline = Pipeline::new(CellSize::default());
        pipeline.budget = FrameBudget::default().max_bytes(1 << 20).max_frames(240);
        let out = pipeline.process_bytes(&gif).unwrap();
        assert!(out.animated());
        assert!(out.frames.iter().all(|f| f.image.dimensions() == (16, 16)));
        // The budget still bounds the fitted frames.
        pipeline.budget = FrameBudget::default().max_bytes(2048).max_frames(240);
        assert!(matches!(
            pipeline.process_bytes(&gif),
            Err(MicroError::Limit { .. })
        ));
        // At most `max_frames` source frames are read.
        pipeline.budget = FrameBudget::default().max_frames(3);
        assert!(pipeline.process_bytes(&gif).unwrap().frames.len() <= 3);
    }

    fn jpeg() -> Vec<u8> {
        let mut bytes = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(32, 32, Rgba([0, 160, 0, 255])))
            .to_rgb8()
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn authoring_reads_jpeg_and_package_images_do_not() {
        let pipeline = Pipeline::new(CellSize::default());
        let jpeg = jpeg();
        assert_eq!(
            pipeline.process_bytes(&jpeg).unwrap().still().dimensions(),
            (16, 16)
        );
        let limits = PackageLimits::default();
        assert!(pipeline.process_package_bytes(&jpeg, &limits).is_err());
        let png = encode_png(&Raster::filled(16, 16, [0, 0, 0, 255])).unwrap();
        assert!(pipeline.process_package_bytes(&png, &limits).is_ok());
        // Over the package limits: refused from the header.
        let big = encode_png(&Raster::filled(300, 10, [0, 0, 0, 255])).unwrap();
        assert!(matches!(
            pipeline.process_package_bytes(&big, &limits),
            Err(MicroError::Limit { .. })
        ));
    }

    #[test]
    fn preview_is_one_column_per_pixel() {
        let processed =
            Pipeline::new(CellSize::default()).process_image(&Raster::filled(4, 4, [0, 0, 0, 255]));
        let console = Console::builder().width(40).build();
        let lines = console.render_lines(&processed.preview(), &console.options(), false);
        assert_eq!(lines.len(), 8);
        assert!(
            lines
                .iter()
                .all(|line| line.iter().map(Segment::cell_length).sum::<usize>() == 16)
        );
    }
}
