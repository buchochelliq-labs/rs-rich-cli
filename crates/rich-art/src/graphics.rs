//! Shared pieces of the terminal graphics protocols: images fitted to an
//! exact number of cells, animation frames resampled for them, and the
//! overlay that draws an image over cells a line already holds.
//!
//! Kitty ([`crate::kitty`]), iTerm2 ([`crate::iterm`]) and inline Sixel
//! ([`SixelArt::encode_cells`](crate::SixelArt::encode_cells)) all start here: a protocol
//! image that must take exactly `cols × rows` cells is drawn from a raster of
//! exactly `cols × cell width` by `rows × cell height` pixels, so the
//! terminal never has to scale it and never lets it spill into the next cell.
//!
//! Requires the `image` feature.

use std::io::Cursor;
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageError, RgbaImage};

use crate::Raster;
use crate::decode::DecodeError;
use crate::image_art::{ImageAnchor, ImageFit};
use crate::resample::{self, Filter};

/// The size of one terminal cell in pixels: rs-rich-plugin-api's
/// `CellPixels`, the type a
/// render environment's `TargetCapabilities` carries, re-exported here
/// beside the functions that take it.
pub use rich_plugin_api::environment::CellPixels;

/// `image` scaled to fit `cols × rows` cells of `cell` pixels, keeping its
/// aspect ratio, centred on a transparent canvas of exactly that size.
///
/// ```
/// use rich_art::Raster;
/// use rich_art::graphics::{CellPixels, fit_to_cells};
///
/// let wide = Raster::filled(40, 10, [255, 0, 0, 255]);
/// let fitted = fit_to_cells(&wide, 2, 1, CellPixels::new(8, 16));
/// assert_eq!(fitted.dimensions(), (16, 16));
/// ```
pub fn fit_to_cells(image: &Raster, cols: usize, rows: usize, cell: CellPixels) -> Raster {
    Raster::from_rgba8(fit_cells(image.dynamic(), cols, rows, cell))
}

pub(crate) fn fit_cells(
    image: &DynamicImage,
    cols: usize,
    rows: usize,
    cell: CellPixels,
) -> RgbaImage {
    let (width, height) = cell.span(cols, rows);
    fit_pixels(image, width, height)
}

/// The size [`fit_to_pixels`] scales an `iw × ih` image to inside
/// `width × height` pixels: the largest of the same shape that fits.
pub(crate) fn contained_size(iw: u32, ih: u32, width: u32, height: u32) -> (u32, u32) {
    let (iw, ih) = (iw.max(1), ih.max(1));
    let scale = f64::min(width as f64 / iw as f64, height as f64 / ih as f64);
    let fw = ((iw as f64 * scale).round() as u32).clamp(1, width);
    let fh = ((ih as f64 * scale).round() as u32).clamp(1, height);
    (fw, fh)
}

/// `image` scaled to fit `width × height` pixels, keeping its aspect ratio,
/// centred on a transparent canvas of exactly that size.
pub fn fit_to_pixels(image: &Raster, width: u32, height: u32) -> Raster {
    Raster::from_rgba8(fit_pixels(image.dynamic(), width, height))
}

pub(crate) fn fit_pixels(image: &DynamicImage, width: u32, height: u32) -> RgbaImage {
    let (iw, ih) = (image.width().max(1), image.height().max(1));
    let scale = f64::min(width as f64 / iw as f64, height as f64 / ih as f64);
    let (fw, fh) = contained_size(iw, ih, width, height);
    let filter = if scale < 1.0 {
        FilterType::Lanczos3
    } else {
        // Upscaling a tiny icon: keep its pixels crisp.
        FilterType::Nearest
    };
    let scaled = (filter == FilterType::Lanczos3)
        .then(|| resample::resize_rgba(image, Filter::Lanczos3, fw, fh))
        .flatten()
        .unwrap_or_else(|| image.resize_exact(fw, fh, filter).to_rgba8());
    let mut canvas = RgbaImage::new(width, height);
    let (x, y) = ((width - fw) / 2, (height - fh) / 2);
    image::imageops::overlay(&mut canvas, &scaled, x as i64, y as i64);
    canvas
}

/// `image` filling exactly `width × height` pixels the way `fit` says:
/// [`Contain`](ImageFit::Contain) (and [`Native`](ImageFit::Native)) as
/// [`fit_to_pixels`]; [`Cover`](ImageFit::Cover) scaled to cover the canvas
/// and cropped to it, keeping the part `anchor` names;
/// [`Stretch`](ImageFit::Stretch) scaled to it, ignoring the aspect ratio.
/// Alpha is kept. Downscaling uses Lanczos3, upscaling nearest-neighbour, so
/// a tiny source stays crisp.
pub fn fill_pixels(
    image: &Raster,
    width: u32,
    height: u32,
    fit: ImageFit,
    anchor: ImageAnchor,
) -> Raster {
    Raster::from_rgba8(fill(image.dynamic(), width, height, fit, anchor))
}

pub(crate) fn fill(
    image: &DynamicImage,
    width: u32,
    height: u32,
    fit: ImageFit,
    anchor: ImageAnchor,
) -> RgbaImage {
    let (width, height) = (width.max(1), height.max(1));
    let (iw, ih) = (image.width().max(1), image.height().max(1));
    let filter = |scale: f64| {
        if scale < 1.0 {
            FilterType::Lanczos3
        } else {
            FilterType::Nearest
        }
    };
    match fit {
        ImageFit::Contain | ImageFit::Native => fit_pixels(image, width, height),
        ImageFit::Stretch => {
            let scale = f64::min(width as f64 / iw as f64, height as f64 / ih as f64);
            (scale < 1.0)
                .then(|| resample::resize_rgba(image, Filter::Lanczos3, width, height))
                .flatten()
                .unwrap_or_else(|| image.resize_exact(width, height, filter(scale)).to_rgba8())
        }
        ImageFit::Cover => {
            // The smallest size of the same shape that covers the canvas.
            let scale = f64::max(width as f64 / iw as f64, height as f64 / ih as f64);
            let rw = ((iw as f64 * scale).ceil() as u32).max(width);
            let rh = ((ih as f64 * scale).ceil() as u32).max(height);
            let x = match anchor {
                ImageAnchor::Left | ImageAnchor::TopLeft | ImageAnchor::BottomLeft => 0,
                ImageAnchor::Right | ImageAnchor::TopRight | ImageAnchor::BottomRight => rw - width,
                _ => (rw - width) / 2,
            };
            let y = match anchor {
                ImageAnchor::Top | ImageAnchor::TopLeft | ImageAnchor::TopRight => 0,
                ImageAnchor::Bottom | ImageAnchor::BottomLeft | ImageAnchor::BottomRight => {
                    rh - height
                }
                _ => (rh - height) / 2,
            };
            // Resampling only the pixels the crop keeps.
            let resized = (scale < 1.0)
                .then(|| {
                    let filter = Filter::Lanczos3;
                    resample::resize_crop(image, filter, (rw, rh), (x, y), (width, height))
                })
                .flatten();
            resized.map(DynamicImage::into_rgba8).unwrap_or_else(|| {
                image
                    .resize_exact(rw, rh, filter(scale))
                    .crop_imm(x, y, width, height)
                    .to_rgba8()
            })
        }
    }
}

/// `image` with `transforms` applied (rotation, flips, brightness,
/// contrast, gamma, grayscale), keeping its alpha: the adjustments
/// [`ImageArt`](crate::ImageArt) makes before fitting, for callers that fit
/// themselves.
pub fn adjust(image: &Raster, transforms: crate::ImageTransforms) -> Raster {
    Raster::from_dynamic(crate::transform::prepare(image.dynamic(), transforms, None).0)
}

/// `image` sharpened with an unsharp mask of radius `sigma` pixels, leaving
/// differences below `threshold` (0–255) alone. Alpha is not touched.
pub fn sharpen(image: &Raster, sigma: f32, threshold: i32) -> Raster {
    let image = image.rgba8();
    let mut sharpened = image::imageops::unsharpen(&*image, sigma.max(0.1), threshold);
    for (out, source) in sharpened.pixels_mut().zip(image.pixels()) {
        out.0[3] = source.0[3];
    }
    Raster::from_rgba8(sharpened)
}

/// Make every pixel fully opaque or fully transparent: alpha below `cutoff`
/// becomes a transparent black pixel, the rest opaque. GIF and most
/// protocols draw transparency this way, so deciding it once, here, keeps
/// every frame's edges the same.
pub fn threshold_alpha(image: &mut Raster, cutoff: u8) {
    for pixel in image.rgba8_mut().pixels_mut() {
        if pixel.0[3] < cutoff {
            pixel.0 = [0, 0, 0, 0];
        } else {
            pixel.0[3] = 255;
        }
    }
}

/// Reduce `image` to `mode`'s palette with `dither`, as
/// [`ImageArt`](crate::ImageArt) does its final raster. Transparent pixels
/// (alpha under half) stay transparent and take no diffused error; the rest
/// become opaque palette colours. [`ImageColorMode::TrueColor`](crate::ImageColorMode::TrueColor) leaves the
/// image as it is.
pub fn reduce_colors(
    image: &mut Raster,
    mode: crate::ImageColorMode,
    dither: crate::Dither,
    distance: crate::ColorDistance,
) {
    reduce_rgba(image.rgba8_mut(), mode, dither, distance);
}

pub(crate) fn reduce_rgba(
    image: &mut RgbaImage,
    mode: crate::ImageColorMode,
    dither: crate::Dither,
    distance: crate::ColorDistance,
) {
    let clear: Vec<bool> = image.pixels().map(|pixel| pixel.0[3] < 128).collect();
    if crate::image_color::preprocess(image, mode, dither, distance, Some(&clear)).is_none() {
        return;
    }
    for (pixel, clear) in image.pixels_mut().zip(clear) {
        if clear {
            pixel.0 = [0, 0, 0, 0];
        }
    }
}

/// One frame of an animation, as a full canvas, and how long it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimationFrame {
    /// The whole canvas at this frame.
    pub image: Raster,
    /// How long the frame shows.
    pub delay: Duration,
}

/// Bounds on decoding and resampling an animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameBudget {
    /// Decoded bytes all frames may take together, at canvas size.
    pub max_bytes: usize,
    /// Frames kept at most; later frames are dropped.
    pub max_frames: usize,
    /// The shortest time a frame shows: faster frames are merged into the
    /// next, so an animation never repaints faster than this.
    pub min_delay: Duration,
}

impl FrameBudget {
    /// Set `max_bytes`: decoded bytes all frames may take together, at canvas size.
    #[must_use]
    pub fn max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Set `max_frames`: frames kept at most; later frames are dropped.
    #[must_use]
    pub fn max_frames(mut self, max_frames: usize) -> Self {
        self.max_frames = max_frames;
        self
    }

    /// Set `min_delay`: the shortest time a frame shows: faster frames are merged into the.
    #[must_use]
    pub fn min_delay(mut self, min_delay: Duration) -> Self {
        self.min_delay = min_delay;
        self
    }
}

impl Default for FrameBudget {
    fn default() -> Self {
        FrameBudget {
            max_bytes: 64 * 1024 * 1024,
            max_frames: 256,
            // 25 frames a second.
            min_delay: Duration::from_millis(40),
        }
    }
}

/// A browser's substitute for a GIF's "as fast as you can" delay of zero.
const ZERO_DELAY: Duration = Duration::from_millis(100);

fn over_budget() -> DecodeError {
    DecodeError::TooLarge
}

/// A still image's one frame, decoded only if its canvas fits
/// `budget.max_bytes` (four bytes a pixel), as each animation frame must.
fn still_frame(
    decoder: impl image::ImageDecoder,
    budget: FrameBudget,
) -> Result<Vec<AnimationFrame>, DecodeError> {
    // The header's size, checked before a pixel is decoded.
    let (width, height) = decoder.dimensions();
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(over_budget)?;
    if size > budget.max_bytes {
        return Err(over_budget());
    }
    let image = Raster::from_rgba8(
        DynamicImage::from_decoder(decoder)
            .map_err(crate::decode::DecodeError::from_image)?
            .to_rgba8(),
    );
    Ok(vec![AnimationFrame {
        image,
        delay: ZERO_DELAY,
    }])
}

/// Whether `bytes` start like a WebP file: a RIFF container of form `WEBP`.
pub(crate) fn is_webp(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP"
}

/// Decode an animated GIF, APNG or animated WebP into full-canvas frames
/// under `budget`. A still PNG or WebP decodes to one frame. Frames past
/// `budget.max_frames` are dropped; decoding stops with an error when the
/// frames so far take more than `budget.max_bytes`, and a still image whose
/// canvas alone takes more is refused before it is decoded.
///
/// The default [`DecodeLimits`](crate::decode::DecodeLimits)' pixel cap
/// applies to the canvas, checked from the header before decoding.
pub fn decode_animation(
    bytes: &[u8],
    budget: FrameBudget,
) -> Result<Vec<AnimationFrame>, DecodeError> {
    decode_animation_with(bytes, budget, &crate::decode::DecodeLimits::default())
}

/// [`decode_animation`] within `limits` too: every decoder gets them, and
/// a canvas over `limits.max_pixels` is refused from the header.
pub(crate) fn decode_animation_with(
    bytes: &[u8],
    budget: FrameBudget,
    limits: &crate::decode::DecodeLimits,
) -> Result<Vec<AnimationFrame>, DecodeError> {
    let max_bytes = u64::try_from(budget.max_bytes).unwrap_or(u64::MAX);
    let limits = limits.max_bytes(limits.max_bytes.min(max_bytes));
    let canvas = |(width, height): (u32, u32)| {
        if limits.allows(width, height) {
            Ok(())
        } else {
            Err(over_budget())
        }
    };
    let frames: Box<dyn Iterator<Item = Result<Frame, ImageError>>> = if bytes.starts_with(b"GIF8")
    {
        let mut decoder =
            GifDecoder::new(Cursor::new(bytes)).map_err(crate::decode::DecodeError::from_image)?;
        decoder
            .set_limits(limits.image_limits())
            .map_err(crate::decode::DecodeError::from_image)?;
        canvas(decoder.dimensions())?;
        Box::new(decoder.into_frames())
    } else if is_webp(bytes) {
        let mut decoder =
            WebPDecoder::new(Cursor::new(bytes)).map_err(crate::decode::DecodeError::from_image)?;
        decoder
            .set_limits(limits.image_limits())
            .map_err(crate::decode::DecodeError::from_image)?;
        canvas(decoder.dimensions())?;
        if decoder.has_animation() {
            Box::new(decoder.into_frames())
        } else {
            return still_frame(decoder, budget);
        }
    } else {
        let mut decoder =
            PngDecoder::new(Cursor::new(bytes)).map_err(crate::decode::DecodeError::from_image)?;
        decoder
            .set_limits(limits.image_limits())
            .map_err(crate::decode::DecodeError::from_image)?;
        canvas(decoder.dimensions())?;
        if decoder
            .is_apng()
            .map_err(crate::decode::DecodeError::from_image)?
        {
            Box::new(
                decoder
                    .apng()
                    .map_err(crate::decode::DecodeError::from_image)?
                    .into_frames(),
            )
        } else {
            return still_frame(decoder, budget);
        }
    };
    let mut used = 0usize;
    let mut out = Vec::new();
    for frame in frames.take(budget.max_frames.max(1)) {
        let frame = frame.map_err(crate::decode::DecodeError::from_image)?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let millis = numer.checked_div(denom).unwrap_or(0);
        let buffer = frame.into_buffer();
        let size = (buffer.width() as usize)
            .checked_mul(buffer.height() as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(over_budget)?;
        used = used.checked_add(size).ok_or_else(over_budget)?;
        if used > budget.max_bytes {
            return Err(over_budget());
        }
        out.push(AnimationFrame {
            image: Raster::from_rgba8(buffer),
            delay: if millis == 0 {
                ZERO_DELAY
            } else {
                Duration::from_millis(u64::from(millis))
            },
        });
    }
    Ok(out)
}

/// `frames` fitted to `width × height` pixels, then deduplicated (a frame
/// equal to the one before it only lengthens that one) and rate-limited (a
/// frame shorter than `budget.min_delay` is merged into the next). The
/// result always holds at least one frame when `frames` does.
pub fn resample(
    frames: &[AnimationFrame],
    width: u32,
    height: u32,
    budget: FrameBudget,
) -> Vec<AnimationFrame> {
    let mut out: Vec<AnimationFrame> = Vec::new();
    // Time owed by frames that were too short to show on their own.
    let mut carried = Duration::ZERO;
    for (index, frame) in frames.iter().enumerate() {
        let delay = frame.delay + carried;
        let last = index + 1 == frames.len();
        if delay < budget.min_delay && !last {
            carried = delay;
            continue;
        }
        carried = Duration::ZERO;
        let image = fit_to_pixels(&frame.image, width, height);
        match out.last_mut() {
            Some(previous) if previous.image == image => previous.delay += delay,
            _ => out.push(AnimationFrame { image, delay }),
        }
    }
    out
}

/// `image` as PNG bytes (8-bit RGBA).
pub fn encode_png(image: &Raster) -> Option<Vec<u8>> {
    encode_png_rgba(&image.rgba8())
}

pub(crate) fn encode_png_rgba(image: &RgbaImage) -> Option<Vec<u8>> {
    encode_png_checked(image).ok()
}

/// [`encode_png`], keeping the encoder's error.
pub(crate) fn encode_png_checked(image: &RgbaImage) -> Result<Vec<u8>, ImageError> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(out)
}

/// `frames` as an animated GIF that loops forever, or `None` when there is
/// nothing to encode.
pub fn encode_gif(frames: &[AnimationFrame]) -> Option<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    if frames.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new_with_speed(&mut out, 10);
        encoder.set_repeat(Repeat::Infinite).ok()?;
        let frames = frames.iter().map(|frame| {
            let millis = u32::try_from(frame.delay.as_millis()).unwrap_or(u32::MAX);
            Frame::from_parts(
                frame.image.rgba8().into_owned(),
                0,
                0,
                image::Delay::from_numer_denom_ms(millis, 1),
            )
        });
        encoder.encode_frames(frames).ok()?;
    }
    Some(out)
}

#[cfg(any(feature = "kitty", feature = "iterm"))]
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding, as every graphics protocol wants it.
#[cfg(any(feature = "kitty", feature = "iterm"))]
pub(crate) fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(BASE64[(n >> 18) as usize & 63] as char);
        out.push(BASE64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            BASE64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            BASE64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Save the cursor (DECSC).
pub const SAVE_CURSOR: &str = "\x1b7";
/// Restore the cursor (DECRC).
pub const RESTORE_CURSOR: &str = "\x1b8";

/// The two escapes that draw `image` (an escape that draws at the cursor and
/// may move it) over `cols` cells a line is about to print: write the first,
/// then the cells, then the second. The cursor is saved before the cells,
/// restored to draw the image over them, and restored again then moved
/// forward past them, so wherever the protocol leaves the cursor the line
/// continues right after the cells.
pub fn overlay(image: &str, cols: usize) -> (String, String) {
    let mut after = String::with_capacity(image.len() + 16);
    after.push_str(RESTORE_CURSOR);
    after.push_str(image);
    after.push_str(RESTORE_CURSOR);
    if cols > 0 {
        after.push_str(&format!("\x1b[{cols}C"));
    }
    (SAVE_CURSOR.to_string(), after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[cfg(any(feature = "kitty", feature = "iterm"))]
    #[test]
    fn base64_matches_the_rfc_vectors() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }

    #[test]
    fn fitting_gives_the_exact_canvas_and_centres() {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 255])));
        let fitted = fit_to_cells(
            &crate::Raster::from_dynamic(image.clone()),
            2,
            1,
            CellPixels::new(8, 16),
        );
        assert_eq!(fitted.dimensions(), (16, 16));
        let wide = fit_to_pixels(&crate::Raster::from_dynamic(image.clone()), 32, 16).to_rgba8();
        assert_eq!(wide.dimensions(), (32, 16));
        // A square in a 2:1 box: transparent margins left and right.
        assert_eq!(wide.get_pixel(0, 8).0[3], 0);
        assert_eq!(wide.get_pixel(16, 8).0, [255, 0, 0, 255]);
    }

    #[test]
    fn cover_crops_to_the_anchor_and_stretch_fills() {
        // A 4x2 image: left half red, right half blue.
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(4, 2, |x, _| {
            if x < 2 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 255])
            }
        }));
        let left = fill_pixels(
            &crate::Raster::from_dynamic(image.clone()),
            2,
            2,
            ImageFit::Cover,
            ImageAnchor::Left,
        )
        .to_rgba8();
        assert_eq!(left.dimensions(), (2, 2));
        assert!(left.pixels().all(|p| p.0 == [255, 0, 0, 255]));
        let right = fill_pixels(
            &crate::Raster::from_dynamic(image.clone()),
            2,
            2,
            ImageFit::Cover,
            ImageAnchor::Right,
        )
        .to_rgba8();
        assert!(right.pixels().all(|p| p.0 == [0, 0, 255, 255]));
        let stretched = fill_pixels(
            &crate::Raster::from_dynamic(image.clone()),
            8,
            8,
            ImageFit::Stretch,
            ImageAnchor::Center,
        )
        .to_rgba8();
        assert_eq!(stretched.dimensions(), (8, 8));
        assert!(stretched.pixels().all(|p| p.0[3] == 255));
        // Contain leaves transparent margins.
        let contained = fill_pixels(
            &crate::Raster::from_dynamic(image.clone()),
            4,
            4,
            ImageFit::Contain,
            ImageAnchor::Center,
        )
        .to_rgba8();
        assert_eq!(contained.get_pixel(0, 0).0[3], 0);
    }

    #[test]
    fn adjustments_sharpening_and_alpha_keep_transparency() {
        let mut image = RgbaImage::from_pixel(3, 3, Rgba([100, 100, 100, 255]));
        image.put_pixel(1, 1, Rgba([200, 200, 200, 255]));
        image.put_pixel(0, 0, Rgba([50, 50, 50, 10]));
        let contrasted = adjust(
            &crate::Raster::from_dynamic((DynamicImage::ImageRgba8(image.clone())).clone()),
            crate::ImageTransforms {
                contrast: 2.0,
                ..Default::default()
            },
        )
        .to_rgba8();
        assert!(contrasted.get_pixel(1, 1).0[0] > 200);
        assert_eq!(contrasted.get_pixel(0, 0).0[3], 10);
        let sharp = sharpen(&crate::Raster::from_rgba8(image.clone()), 1.0, 0).to_rgba8();
        assert!(sharp.get_pixel(1, 1).0[0] >= 200);
        assert_eq!(sharp.get_pixel(0, 0).0[3], 10);
        let mut binary = crate::Raster::from_rgba8(image.clone());
        threshold_alpha(&mut binary, 128);
        let mut reduced = binary.clone();
        let binary = binary.to_rgba8();
        assert_eq!(binary.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(binary.get_pixel(1, 1).0[3], 255);
        reduce_colors(
            &mut reduced,
            crate::ImageColorMode::Ansi16,
            crate::Dither::None,
            crate::ColorDistance::Rgb,
        );
        let reduced = reduced.to_rgba8();
        assert_eq!(reduced.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(reduced.get_pixel(1, 1).0[3], 255);
    }

    #[test]
    fn resampling_dedupes_and_rate_limits() {
        let red = RgbaImage::from_pixel(2, 2, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(2, 2, Rgba([0, 0, 255, 255]));
        let frame = |image: &RgbaImage, ms| AnimationFrame {
            image: crate::Raster::from_rgba8(image.clone()),
            delay: Duration::from_millis(ms),
        };
        let frames = [
            frame(&red, 100),
            frame(&red, 100),
            frame(&blue, 10),
            frame(&red, 50),
        ];
        let out = resample(&frames, 4, 4, FrameBudget::default());
        // red 200ms; blue's 10ms is carried into the red that follows it.
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].delay, Duration::from_millis(260));
        let frames = [frame(&red, 100), frame(&blue, 100)];
        assert_eq!(resample(&frames, 4, 4, FrameBudget::default()).len(), 2);
    }

    #[test]
    fn overlay_saves_restores_and_steps_past_the_cells() {
        let (before, after) = overlay("IMG", 2);
        assert_eq!(before, "\x1b7");
        assert_eq!(after, "\x1b8IMG\x1b8\x1b[2C");
    }

    #[test]
    fn gif_round_trips_through_the_decoder() {
        let red = RgbaImage::from_pixel(2, 2, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(2, 2, Rgba([0, 0, 255, 255]));
        let frames = vec![
            AnimationFrame {
                image: crate::Raster::from_rgba8(red),
                delay: Duration::from_millis(100),
            },
            AnimationFrame {
                image: crate::Raster::from_rgba8(blue),
                delay: Duration::from_millis(200),
            },
        ];
        let gif = encode_gif(&frames).expect("encodes");
        let decoded = decode_animation(&gif, FrameBudget::default()).expect("decodes");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[1].delay, Duration::from_millis(200));
        let png = encode_png(&frames[0].image).expect("png");
        assert_eq!(
            decode_animation(&png, FrameBudget::default())
                .unwrap()
                .len(),
            1
        );
    }
}
