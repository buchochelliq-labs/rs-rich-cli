//! Animated GIFs (and animated WebPs) played in the terminal as ASCII/ANSI
//! art.
//!
//! Frames use [`AsciiArt`](crate::AsciiArt) by default, or explicitly selected
//! [`BlockArt`](crate::BlockArt) on color terminals, and are drawn in
//! place through `rich`'s [`Live`] display, honouring the GIF's own per-frame
//! delays. Frame disposal (background / previous) is handled by the `image`
//! decoder, so every frame arrives as a full canvas. A WebP, animated or
//! still, is read the same way; a still one is a single frame.
//!
//! Requires the non-default `animation` feature.
//!
//! ```
//! use rich::Console;
//! use rich_art::AnimatedArt;
//!
//! // `AnimatedArt::from_path("spin.gif")?` reads a file.
//! static BALL: &[u8] = include_bytes!("../examples/assets/ball.gif");
//! let art = AnimatedArt::from_bytes(BALL)?.width(16).color(true).max_fps(20.0);
//! assert!(art.frame_count() > 1);
//! // `play_stdout` plays it in place in the terminal; here, into a buffer.
//! let mut out = Vec::new();
//! art.play(Console::builder().width(20).build(), &mut out)?;
//! assert!(!out.is_empty());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::io::Write;
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, Frames, ImageDecoder};

use crate::decode::{DecodeError, DecodeLimits};

/// A still picture as a one-frame animation, its canvas checked against
/// `limits` first.
fn still(
    decoder: impl image::ImageDecoder,
    limits: &DecodeLimits,
) -> Result<((u32, u32), usize, Frames<'static>), DecodeError> {
    // Checked from the header, before a pixel is decoded.
    let dimensions = decoder.dimensions();
    if !limits.fits(dimensions.0, dimensions.1) {
        return Err(DecodeError::TooLarge);
    }
    let still = image::Frame::new(
        DynamicImage::from_decoder(decoder)
            .map_err(crate::decode::DecodeError::from_image)?
            .to_rgba8(),
    );
    let one: Frames<'static> = Frames::new(Box::new(std::iter::once(Ok(still))));
    Ok((dimensions, 1, one))
}

use rich::protocol::Renderable;
use rich::{Console, Control, Live};

use crate::ascii::AsciiArt;
use crate::{BlockArt, ColorDistance, Dither, ImageColorMode};

/// A GIF's `0` delay means "as fast as possible"; browsers substitute 100ms and
/// so do we, otherwise such GIFs spin at whatever speed the terminal allows.
const ZERO_DELAY_SUBSTITUTE: Duration = Duration::from_millis(100);

/// How many times playback repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    /// Play through once.
    #[default]
    Once,
    /// Play a fixed number of times.
    Times(usize),
    /// Loop until the process is interrupted.
    Forever,
}

/// One decoded frame: a full canvas plus how long it should be shown.
#[derive(Clone)]
struct Frame {
    image: std::sync::Arc<DynamicImage>,
    delay: Duration,
}

/// An animated GIF, renderable as terminal art.
///
/// ```
/// use rich_art::graphics::{AnimationFrame, encode_gif};
/// use rich_art::{AnimatedArt, Raster};
/// use std::time::Duration;
///
/// let frame = |rgba| AnimationFrame {
///     image: Raster::filled(4, 4, rgba),
///     delay: Duration::from_millis(100),
/// };
/// let gif = encode_gif(&[frame([255, 0, 0, 255]), frame([0, 0, 255, 255])]).unwrap();
/// let art = AnimatedArt::from_bytes(&gif).unwrap();
/// assert_eq!(art.frame_count(), 2);
/// assert_eq!(art.duration(), Duration::from_millis(200));
/// ```
#[derive(Clone)]
#[must_use = "builder methods return a new value; it does nothing until it is rendered or used"]
pub struct AnimatedArt {
    frames: Vec<Frame>,
    width: Option<usize>,
    height: Option<usize>,
    ramp: Option<String>,
    invert: bool,
    color: bool,
    blocks: bool,
    color_mode: ImageColorMode,
    dither: Dither,
    distance: ColorDistance,
    repeat: Repeat,
    /// Lower bound on a frame's on-screen time, i.e. an upper bound on frame
    /// rate. Colour art is byte-heavy, so an uncapped fast GIF can outrun a
    /// slow terminal and tear.
    min_delay: Option<Duration>,
}

/// Its size and options, not its pixels.
impl std::fmt::Debug for AnimatedArt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimatedArt")
            .field("frames", &self.frames.len())
            .field("duration", &self.duration())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("ramp", &self.ramp)
            .field("invert", &self.invert)
            .field("color", &self.color)
            .field("blocks", &self.blocks)
            .field("color_mode", &self.color_mode)
            .field("dither", &self.dither)
            .field("distance", &self.distance)
            .field("repeat", &self.repeat)
            .field("min_delay", &self.min_delay)
            .finish()
    }
}

impl AnimatedArt {
    /// Upper bound, in bytes, on the decoded frames an [`AnimatedArt`] keeps
    /// by default: [`DecodeLimits::DEFAULT_MAX_BYTES`].
    ///
    /// Every frame is held as a full-canvas RGBA buffer, so a tiny GIF with a
    /// large logical screen or many frames would otherwise expand into
    /// gigabytes. Decoding stops with [`DecodeError::TooLarge`] as soon as
    /// the frames so far exceed this, matching the 512 MiB `image` allows a
    /// still image by default.
    pub const MAX_DECODED_BYTES: usize = DecodeLimits::DEFAULT_MAX_BYTES as usize;

    /// Decode an animated GIF, APNG or WebP (animated or still; a still
    /// PNG is one frame) from bytes, within the default [`DecodeLimits`].
    ///
    /// Fails with [`DecodeError::TooLarge`] when the canvas alone is over
    /// the pixel cap, when all frames together would take more than
    /// [`MAX_DECODED_BYTES`](Self::MAX_DECODED_BYTES), or when there are
    /// more frames than the frame cap.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        Self::from_bytes_with(bytes, &DecodeLimits::default())
    }

    /// [`from_bytes`](Self::from_bytes) within `limits`: the canvas at most
    /// `max_pixels`, the frames together at most `max_bytes` (four bytes a
    /// pixel each), and at most `max_frames` of them.
    pub fn from_bytes_with(bytes: &[u8], limits: &DecodeLimits) -> Result<Self, DecodeError> {
        let png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
        let ((width, height), frames, iter) = if crate::graphics::is_webp(bytes) {
            let mut decoder = WebPDecoder::new(std::io::Cursor::new(bytes))
                .map_err(crate::decode::DecodeError::from_image)?;
            decoder
                .set_limits(limits.image_limits())
                .map_err(crate::decode::DecodeError::from_image)?;
            let dimensions = decoder.dimensions();
            if decoder.has_animation() {
                (dimensions, count_webp_frames(bytes), decoder.into_frames())
            } else {
                // A still WebP is one frame, shown for the default delay.
                still(decoder, limits)?
            }
        } else if png {
            let mut decoder = PngDecoder::new(std::io::Cursor::new(bytes))
                .map_err(crate::decode::DecodeError::from_image)?;
            decoder
                .set_limits(limits.image_limits())
                .map_err(crate::decode::DecodeError::from_image)?;
            let dimensions = decoder.dimensions();
            if decoder
                .is_apng()
                .map_err(crate::decode::DecodeError::from_image)?
            {
                // The frame count is not pre-scanned; the running total
                // below bounds what decodes.
                (
                    dimensions,
                    1,
                    decoder
                        .apng()
                        .map_err(crate::decode::DecodeError::from_image)?
                        .into_frames(),
                )
            } else {
                still(decoder, limits)?
            }
        } else {
            let mut decoder = GifDecoder::new(std::io::Cursor::new(bytes))
                .map_err(crate::decode::DecodeError::from_image)?;
            // `GifDecoder::new` starts with no limits at all; the caller's
            // apply, so the canvas is checked up front.
            decoder
                .set_limits(limits.image_limits())
                .map_err(crate::decode::DecodeError::from_image)?;
            (
                decoder.dimensions(),
                count_image_blocks(bytes),
                decoder.into_frames(),
            )
        };
        let budget = usize::try_from(limits.max_bytes).unwrap_or(usize::MAX);
        let over_budget = || DecodeError::TooLarge;
        if !limits.allows(width, height) || frames > limits.max_frames {
            return Err(over_budget());
        }
        // Refuse up front, before decoding anything, when the frame count
        // already rules the file out; the running total below still guards
        // whatever the pre-scan cannot see.
        let canvas = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(over_budget)?;
        if canvas
            .checked_mul(frames)
            .is_none_or(|total| total > budget)
        {
            return Err(over_budget());
        }
        let mut used = 0usize;
        let mut decoded = Vec::new();
        for frame in iter {
            let frame = frame.map_err(crate::decode::DecodeError::from_image)?;
            if decoded.len() == limits.max_frames {
                return Err(over_budget());
            }
            let buffer = frame.buffer();
            let size = (buffer.width() as usize)
                .checked_mul(buffer.height() as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(over_budget)?;
            used = used.checked_add(size).ok_or_else(over_budget)?;
            if used > budget {
                return Err(over_budget());
            }
            decoded.push(frame);
        }
        let frames = decoded
            .into_iter()
            .map(|frame| {
                let (numer, denom) = frame.delay().numer_denom_ms();
                let millis = if denom == 0 {
                    0
                } else {
                    u64::from(numer) / u64::from(denom)
                };
                let delay = if millis == 0 {
                    ZERO_DELAY_SUBSTITUTE
                } else {
                    Duration::from_millis(millis)
                };
                Frame {
                    image: std::sync::Arc::new(DynamicImage::ImageRgba8(frame.into_buffer())),
                    delay,
                }
            })
            .collect();
        Ok(AnimatedArt {
            frames,
            width: None,
            height: None,
            ramp: None,
            invert: false,
            color: false,
            blocks: false,
            color_mode: ImageColorMode::TrueColor,
            dither: Dither::None,
            distance: ColorDistance::Rgb,
            repeat: Repeat::Once,
            min_delay: None,
        })
    }

    /// Decode an animated GIF, APNG or WebP from a file, within the
    /// default [`DecodeLimits`].
    pub fn from_path(path: impl AsRef<std::path::Path>) -> Result<Self, DecodeError> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    /// Render this many columns (default: the console width).
    pub fn width(mut self, width: usize) -> Self {
        self.width = Some(width);
        self
    }

    /// Render this many rows (default: from the GIF's aspect ratio).
    pub fn height(mut self, height: usize) -> Self {
        self.height = Some(height);
        self
    }

    /// Use a custom density ramp, darkest character first.
    pub fn ramp(mut self, ramp: impl Into<String>) -> Self {
        self.ramp = Some(ramp.into());
        self
    }

    /// Swap dark and light.
    pub fn invert(mut self, invert: bool) -> Self {
        self.invert = invert;
        self
    }

    /// Colour each cell with its sampled pixel (ANSI art).
    pub fn color(mut self, color: bool) -> Self {
        self.color = color;
        self
    }

    /// Select half-block frames on color terminals. ASCII remains the default
    /// and is always used when color is disabled or output is redirected.
    /// Call `.color(true)` to enable color, as with ASCII frames.
    pub fn blocks(mut self, blocks: bool) -> Self {
        self.blocks = blocks;
        self
    }

    /// How many times to play through.
    /// Quantize every frame to a reduced palette (ANSI256, ANSI16 or
    /// grayscale), as [`ImageArt::color_mode`](crate::ImageArt::color_mode)
    /// does for a still image. It applies to coloured ASCII and to half-block
    /// frames; truecolor (the default) leaves frames unchanged.
    pub fn color_mode(mut self, mode: ImageColorMode) -> Self {
        self.color_mode = mode;
        self
    }

    /// Dither each frame while quantizing. Ignored with truecolor. Every frame
    /// is dithered on its own, so ordered dithering (Bayer) flickers least.
    pub fn dither(mut self, dither: Dither) -> Self {
        self.dither = dither;
        self
    }

    /// How the nearest palette colour is measured. Ignored with truecolor.
    pub fn color_distance(mut self, distance: ColorDistance) -> Self {
        self.distance = distance;
        self
    }

    /// How many times playback repeats; once by default.
    pub fn repeat(mut self, repeat: Repeat) -> Self {
        self.repeat = repeat;
        self
    }

    /// Cap the frame rate. Frames that would display for less than `1/fps`
    /// seconds are held for that long instead.
    pub fn max_fps(mut self, fps: f64) -> Self {
        if fps > 0.0 {
            self.min_delay = Some(Duration::from_secs_f64(1.0 / fps));
        }
        self
    }

    /// Number of decoded frames.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Total run time of one pass, after any frame-rate cap.
    pub fn duration(&self) -> Duration {
        self.frames.iter().map(|f| self.delay_of(f)).sum()
    }

    fn delay_of(&self, frame: &Frame) -> Duration {
        match self.min_delay {
            Some(min) => frame.delay.max(min),
            None => frame.delay,
        }
    }

    /// How long frame `index` is displayed, after any frame-rate cap. Used by
    /// [`Stage`](crate::Stage) to drive each animation on its own clock.
    pub fn frame_delay(&self, index: usize) -> Option<Duration> {
        self.frames.get(index).map(|frame| self.delay_of(frame))
    }

    /// Frame `index` as ASCII art, preserving the original API.
    /// Use [`Self::render_frame`] to honor half-block selection.
    pub fn frame(&self, index: usize) -> Option<AsciiArt> {
        let frame = self.frames.get(index)?;
        let mut art = AsciiArt::from_shared(frame.image.clone())
            .invert(self.invert)
            .color(self.color)
            .color_processing(self.color_mode, self.dither, self.distance);
        if let Some(width) = self.width {
            art = art.width(width);
        }
        if let Some(height) = self.height {
            art = art.height(height);
        }
        if let Some(ramp) = &self.ramp {
            art = art.ramp(ramp.clone());
        }
        Some(art)
    }

    /// A still frame that honors the selected renderer and console capabilities.
    /// In block mode, height caps the rows while preserving aspect ratio.
    /// Ramp and inversion apply to the ASCII fallback, not colored blocks.
    pub fn render_frame(&self, index: usize) -> Option<GifFrame> {
        let ascii = self.frame(index)?;
        let blocks =
            if self.blocks {
                let mut art = BlockArt::from_shared(self.frames[index].image.clone())
                    .color_processing(self.color_mode, self.dither, self.distance);
                if let Some(width) = self.width {
                    art = art.width(width);
                }
                if let Some(height) = self.height {
                    art = art.height(height);
                }
                Some(art)
            } else {
                None
            };
        Some(GifFrame {
            ascii,
            blocks,
            color: self.color,
        })
    }

    /// How many passes to make, or `None` for endless.
    pub(crate) fn passes(&self) -> Option<usize> {
        match self.repeat {
            Repeat::Once => Some(1),
            Repeat::Times(n) => Some(n),
            Repeat::Forever => None,
        }
    }

    /// Play the animation, drawing each frame in place on `writer`.
    ///
    /// A non-terminal console writes the first frame once and returns, even
    /// for infinite repeats. Terminal playback blocks for the animation's duration.
    /// The cursor is hidden during
    /// playback and restored on return.
    ///
    /// **Note:** an interrupt (Ctrl-C) terminates the process without unwinding,
    /// so the cursor can be left hidden. A caller that traps signals should emit
    /// `Control::show_cursor(true)` ([`show_cursor_sequence`](crate::show_cursor_sequence)) on the way out.
    pub fn play<W: Write>(&self, console: Console, mut writer: W) -> std::io::Result<()> {
        if self.frames.is_empty() {
            return Ok(());
        }
        let Some(first) = self.render_frame(0) else {
            return Ok(());
        };

        if !console.is_terminal() {
            writeln!(writer, "{}", console.render_to_string(&first))?;
            return writer.flush();
        }
        let mut live = Live::new(Box::new(first), console, &mut writer);
        live.start();

        let mut pass = 0usize;
        loop {
            for index in 0..self.frames.len() {
                // The first frame of the first pass is already on screen from
                // `start()`; sleep through its delay, then move on.
                if !(pass == 0 && index == 0)
                    && let Some(art) = self.render_frame(index)
                {
                    live.update(Box::new(art));
                }
                std::thread::sleep(self.delay_of(&self.frames[index]));
            }
            pass += 1;
            if let Some(total) = self.passes()
                && pass >= total
            {
                break;
            }
        }

        live.stop();
        writer.flush()
    }

    /// Play to stdout.
    pub fn play_stdout(&self, console: Console) -> std::io::Result<()> {
        let stdout = std::io::stdout();
        let handle = stdout.lock();
        self.play(console, handle)
    }
}

/// An owned GIF frame with capability-aware ASCII / half-block rendering.
pub struct GifFrame {
    ascii: AsciiArt,
    blocks: Option<BlockArt>,
    color: bool,
}

/// Its size and options, not its pixels.
impl std::fmt::Debug for GifFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GifFrame")
            .field("ascii", &self.ascii)
            .field("blocks", &self.blocks)
            .field("color", &self.color)
            .finish()
    }
}

impl GifFrame {
    fn use_blocks(&self, console: &Console) -> bool {
        self.color
            && console.is_terminal()
            && !console.ascii_only()
            && console.color_system().is_some()
            && !console.no_color()
    }

    pub(crate) fn columns(&self, console: &Console, available: usize) -> usize {
        if self.use_blocks(console)
            && let Some(blocks) = &self.blocks
        {
            return blocks.grid(available).0;
        }
        self.ascii.columns(available)
    }
}

impl Renderable for GifFrame {
    fn rich_render(&self, console: &Console, options: &rich::ConsoleOptions) -> Vec<rich::Segment> {
        if self.use_blocks(console)
            && let Some(blocks) = &self.blocks
        {
            return blocks.rich_render(console, options);
        }
        self.ascii.rich_render(console, options)
    }
}

/// The control sequence that re-shows the cursor — useful for a signal handler
/// that has to clean up after an interrupted [`AnimatedArt::play`].
pub fn show_cursor_sequence() -> String {
    Control::show_cursor(true).as_str().to_string()
}

/// A still frame is a renderable in its own right; the animation renders as its
/// first frame so it can be `print`ed like any other art.
impl Renderable for AnimatedArt {
    fn rich_render(
        &self,
        console: &Console,
        options: &rich::console::ConsoleOptions,
    ) -> Vec<rich::segment::Segment> {
        match self.render_frame(0) {
            Some(art) => art.rich_render(console, options),
            None => Vec::new(),
        }
    }
}

/// Count the frames (`ANMF` chunks) of an animated WebP by walking its RIFF
/// chunks, without decoding anything. A truncated or malformed file yields
/// the frames seen so far; the decoder reports the actual error.
fn count_webp_frames(bytes: &[u8]) -> usize {
    let mut at = 12usize;
    let mut count = 0;
    while let Some(header) = bytes.get(at..at.saturating_add(8)) {
        if &header[..4] == b"ANMF" {
            count += 1;
        }
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        // Chunks are padded to an even size.
        match at
            .checked_add(8)
            .and_then(|a| a.checked_add(size))
            .and_then(|a| a.checked_add(size & 1))
        {
            Some(next) => at = next,
            None => break,
        }
    }
    count
}

/// Count the image blocks (frames) in a GIF by walking its block structure,
/// without decompressing anything. A truncated or malformed stream yields the
/// frames seen so far; the decoder reports the actual error.
fn count_image_blocks(bytes: &[u8]) -> usize {
    // Skip a chain of data sub-blocks starting at `at`; returns the index just
    // past the zero-length terminator.
    fn skip_sub_blocks(bytes: &[u8], mut at: usize) -> Option<usize> {
        loop {
            let len = *bytes.get(at)? as usize;
            at += 1 + len;
            if len == 0 {
                return Some(at);
            }
        }
    }
    fn table_len(packed: u8) -> usize {
        if packed & 0x80 == 0 {
            0
        } else {
            3 << ((packed & 0x07) + 1)
        }
    }
    let Some(&screen_packed) = bytes.get(10) else {
        return 0;
    };
    let mut at = 13 + table_len(screen_packed);
    let mut count = 0;
    loop {
        match bytes.get(at) {
            Some(0x2C) => {
                count += 1;
                let Some(&packed) = bytes.get(at + 9) else {
                    return count;
                };
                // Descriptor, local colour table, LZW minimum code size.
                at += 10 + table_len(packed) + 1;
            }
            Some(0x21) => at += 2,
            _ => return count,
        }
        match skip_sub_blocks(bytes, at) {
            Some(next) => at = next,
            None => return count,
        }
    }
}

/// Helpers shared by this module's tests and the [`stage`](crate::stage) ones.
#[cfg(test)]
pub(crate) mod tests_support {
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame as ImageFrame, Rgba, RgbaImage};

    /// Encode a small animated GIF in memory: one solid-colour frame per entry
    /// in `colors`, each shown for `delay_ms`.
    pub(crate) fn make_gif(colors: &[[u8; 3]], delay_ms: u32) -> Vec<u8> {
        let mut buffer = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut buffer);
            for rgb in colors {
                let image = RgbaImage::from_pixel(8, 8, Rgba([rgb[0], rgb[1], rgb[2], 255]));
                let frame =
                    ImageFrame::from_parts(image, 0, 0, Delay::from_numer_denom_ms(delay_ms, 1));
                encoder.encode_frame(frame).expect("encodes");
            }
        }
        buffer
    }

    /// Hand-build a GIF89a whose logical screen is `screen_w` x `screen_h` but
    /// which carries `frames` 1x1 image blocks: a few dozen bytes that decode
    /// to `frames` full-screen canvases.
    pub(crate) fn crafted_gif(screen_w: u16, screen_h: u16, frames: usize) -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&screen_w.to_le_bytes());
        bytes.extend_from_slice(&screen_h.to_le_bytes());
        // Global colour table of two entries, background 0, no aspect.
        bytes.extend_from_slice(&[0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for _ in 0..frames {
            // Image descriptor: at (0, 0), 1x1, no local table.
            bytes.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            // LZW minimum code size 2; codes clear, 0, end; block terminator.
            bytes.extend_from_slice(&[2, 2, 0x44, 0x01, 0]);
        }
        bytes.push(0x3B);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::{crafted_gif, make_gif};
    use super::*;

    #[test]
    fn crafted_gif_decodes_while_small() {
        let art = AnimatedArt::from_bytes(&crafted_gif(4, 3, 2)).expect("decodes");
        assert_eq!(art.frame_count(), 2);
        assert_eq!(art.frames[0].image.width(), 4);
        assert_eq!(art.frames[0].image.height(), 3);
    }

    #[test]
    fn huge_logical_screen_is_a_clean_limit_error() {
        // 62 bytes that claim a 65535x65535 canvas: 17 GB as one RGBA frame.
        let bytes = crafted_gif(u16::MAX, u16::MAX, 1);
        assert!(bytes.len() < 64);
        let error = AnimatedArt::from_bytes(&bytes).expect_err("must refuse");
        assert!(matches!(error, DecodeError::TooLarge), "{error}");
    }

    #[test]
    fn many_full_canvas_frames_are_refused_before_decoding() {
        // ~1 KB that would decode to 64 x 2000x2000 RGBA canvases (1 GB).
        let bytes = crafted_gif(2000, 2000, 64);
        assert!(bytes.len() < 1100);
        let error = AnimatedArt::from_bytes(&bytes).expect_err("must refuse");
        assert!(matches!(error, DecodeError::TooLarge), "{error}");
    }

    #[test]
    fn image_blocks_are_counted_past_extensions() {
        // The encoder writes loop and graphic-control extensions per frame.
        let bytes = make_gif(&[[1, 2, 3], [4, 5, 6], [7, 8, 9]], 10);
        assert_eq!(count_image_blocks(&bytes), 3);
        assert_eq!(count_image_blocks(&crafted_gif(3, 3, 5)), 5);
        assert!(count_image_blocks(&bytes[..bytes.len() / 2]) < 3);
        assert_eq!(count_image_blocks(b"GIF89a"), 0);
    }

    #[test]
    fn decoded_frames_are_capped_in_total() {
        // Each 1x1 frame decodes to a full 100x100 canvas (40 000 bytes).
        let bytes = crafted_gif(100, 100, 10);
        assert_eq!(
            AnimatedArt::from_bytes_with(&bytes, &budget(100 * 100 * 4 * 10))
                .expect("fits exactly")
                .frame_count(),
            10
        );
        let error = AnimatedArt::from_bytes_with(&bytes, &budget(100 * 100 * 4 * 10 - 1))
            .expect_err("one byte over the budget");
        assert!(matches!(error, DecodeError::TooLarge), "{error}");
    }

    fn budget(bytes: u64) -> DecodeLimits {
        DecodeLimits::default().max_bytes(bytes)
    }

    #[test]
    fn still_pictures_are_sized_before_they_are_decoded() {
        // A header with no pixels: refused for its size, not as damaged.
        let huge = crate::decode::header_only_png(100_000, 100_000);
        assert!(matches!(
            AnimatedArt::from_bytes(&huge),
            Err(DecodeError::TooLarge)
        ));
        let png = crate::decode::header_only_png(2000, 2000);
        let pixels = DecodeLimits::default().max_pixels(2000 * 2000 - 1);
        assert!(matches!(
            AnimatedArt::from_bytes_with(&png, &pixels),
            Err(DecodeError::TooLarge)
        ));
        let bytes = DecodeLimits::default().max_bytes(2000 * 2000 * 4 - 1);
        assert!(matches!(
            AnimatedArt::from_bytes_with(&png, &bytes),
            Err(DecodeError::TooLarge)
        ));
        assert!(matches!(
            AnimatedArt::from_bytes(&png),
            Err(DecodeError::Malformed(_))
        ));
    }

    #[test]
    fn frames_and_canvas_are_capped() {
        let bytes = crafted_gif(100, 100, 10);
        let frames = DecodeLimits::default().max_frames(9);
        assert!(matches!(
            AnimatedArt::from_bytes_with(&bytes, &frames),
            Err(DecodeError::TooLarge)
        ));
        let pixels = DecodeLimits::default().max_pixels(100 * 100 - 1);
        assert!(matches!(
            AnimatedArt::from_bytes_with(&bytes, &pixels),
            Err(DecodeError::TooLarge)
        ));
    }

    #[test]
    fn block_frames_follow_color_and_terminal_capabilities() {
        let art = AnimatedArt::from_bytes(&make_gif(&[[230, 20, 60], [0, 120, 255]], 10))
            .unwrap()
            .width(4)
            .height(2)
            .color(true)
            .blocks(true);
        for system in [
            rich::ColorSystem::Truecolor,
            rich::ColorSystem::EightBit,
            rich::ColorSystem::Standard,
        ] {
            let console = Console::builder()
                .force_terminal(true)
                .color_system(Some(system))
                .build();
            let first = console.render_to_string(&art.render_frame(0).unwrap());
            let second = console.render_to_string(&art.render_frame(1).unwrap());
            assert!(first.contains('▀'));
            assert_ne!(first, second);
            assert!(
                !console
                    .render_to_string(&art.frame(0).unwrap())
                    .contains('▀')
            );
        }
        for terminal in [false, true] {
            let console = Console::builder()
                .force_terminal(terminal)
                .no_color(true)
                .build();
            assert_eq!(
                console.render_to_string(&art.render_frame(0).unwrap()),
                console.render_to_string(&art.frame(0).unwrap())
            );
        }
        let ascii_only = Console::builder()
            .force_terminal(true)
            .ascii_only(true)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        assert!(!ascii_only.render_to_string(&art).contains('▀'));
        let shared = art.frames[0].image.clone();
        let before = std::sync::Arc::strong_count(&shared);
        let frame = art.render_frame(0).unwrap();
        assert_eq!(std::sync::Arc::strong_count(&shared), before + 2);
        drop(frame);
        assert_eq!(std::sync::Arc::strong_count(&shared), before);
        let console = Console::builder().force_terminal(true).build();
        let disabled = art.clone().color(false);
        assert!(!console.render_to_string(&disabled).contains('▀'));
        assert!(art.render_frame(99).is_none());
    }

    #[test]
    fn redirected_blocks_never_animate_or_emit_controls() {
        let art = AnimatedArt::from_bytes(&make_gif(&[[50, 100, 200], [255, 0, 0]], 60_000))
            .unwrap()
            .width(4)
            .height(2)
            .color(true)
            .blocks(true)
            .repeat(Repeat::Forever);
        let console = Console::builder().force_terminal(false).build();
        let expected = format!("{}\n", console.render_to_string(&art.frame(0).unwrap()));
        let mut out = Vec::new();
        art.play(console, &mut out).unwrap();
        assert_eq!(out, expected.as_bytes());
        assert!(!out.contains(&0x1b));
    }

    #[test]
    fn odd_height_transparent_gif_uses_existing_block_compositing() {
        use image::{Frame as ImageFrame, Rgba, RgbaImage};
        let mut pixels = RgbaImage::from_pixel(3, 5, Rgba([0, 0, 0, 0]));
        pixels.put_pixel(1, 4, Rgba([255, 0, 0, 255]));
        let mut bytes = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut bytes)
            .encode_frame(ImageFrame::new(pixels))
            .unwrap();
        let art = AnimatedArt::from_bytes(&bytes)
            .unwrap()
            .width(3)
            .color(true)
            .blocks(true);
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        let frame = art.render_frame(0).unwrap();
        let expected = BlockArt::from_shared(art.frames[0].image.clone()).width(3);
        assert_eq!(
            console.render_to_string(&frame),
            console.render_to_string(&expected)
        );
        assert_eq!(frame.columns(&console, 80), 3);
        assert_eq!(console.render_to_string(&frame).matches('▀').count(), 9);
    }

    #[test]
    fn decodes_frames_and_delays() {
        let bytes = make_gif(&[[0, 0, 0], [255, 255, 255], [128, 128, 128]], 50);
        let art = AnimatedArt::from_bytes(&bytes).expect("decodes");
        assert_eq!(art.frame_count(), 3);
        // GIF stores delays in centiseconds, so 50ms round-trips exactly.
        assert_eq!(art.duration(), Duration::from_millis(150));
    }

    #[test]
    fn zero_delay_is_substituted() {
        let bytes = make_gif(&[[0, 0, 0], [255, 255, 255]], 0);
        let art = AnimatedArt::from_bytes(&bytes).expect("decodes");
        assert_eq!(art.duration(), ZERO_DELAY_SUBSTITUTE * 2);
    }

    #[test]
    fn max_fps_raises_short_delays() {
        let bytes = make_gif(&[[0, 0, 0], [255, 255, 255]], 10);
        let art = AnimatedArt::from_bytes(&bytes)
            .expect("decodes")
            .max_fps(20.0);
        // 10ms frames held to 50ms each by the 20fps cap.
        assert_eq!(art.duration(), Duration::from_millis(100));
    }

    #[test]
    fn frames_carry_the_render_options() {
        let ramp: Vec<char> = crate::ascii::DEFAULT_RAMP.chars().collect();
        let bytes = make_gif(&[[0, 0, 0]], 50);
        let art = AnimatedArt::from_bytes(&bytes)
            .expect("decodes")
            .width(4)
            .height(1);
        let frame = art.frame(0).expect("a frame");
        assert_eq!(frame.to_text(4), format!("{0}{0}{0}{0}", ramp[0]));
        assert!(art.frame(99).is_none());
    }

    #[test]
    fn playback_writes_frames_and_restores_the_cursor() {
        let bytes = make_gif(&[[0, 0, 0], [255, 255, 255]], 0);
        let art = AnimatedArt::from_bytes(&bytes)
            .expect("decodes")
            .width(4)
            .height(1)
            .max_fps(1000.0); // keep the test fast
        let console = Console::builder().force_terminal(true).width(20).build();
        let mut out = Vec::new();
        art.play(console, &mut out).expect("plays");
        let text = String::from_utf8(out).expect("utf-8");
        // Hides the cursor to start and shows it again at the end.
        assert!(text.starts_with("\x1b[?25l"), "got {text:?}");
        assert!(text.ends_with("\x1b[?25h"), "got {text:?}");
    }

    #[test]
    fn redirected_forever_animation_prints_first_frame_once() {
        let art = AnimatedArt::from_bytes(&make_gif(&[[0, 0, 0], [255, 255, 255]], 60_000))
            .unwrap()
            .width(4)
            .height(1)
            .repeat(Repeat::Forever);
        let console = Console::builder().force_terminal(false).width(20).build();
        let expected = format!("{}\n", console.render_to_string(&art.frame(0).unwrap()));
        let mut output = Vec::new();
        art.play(console, &mut output).unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), expected);
    }

    #[test]
    fn redirected_playback_propagates_write_failure() {
        struct Broken;
        impl std::io::Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let art = AnimatedArt::from_bytes(&make_gif(&[[0, 0, 0]], 50)).unwrap();
        let console = Console::builder().force_terminal(false).build();
        assert_eq!(
            art.play(console, &mut Broken).unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn frames_follow_the_reduced_palette() {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .width(8)
            .build();
        let bytes = make_gif(&[[230, 20, 60], [0, 120, 255]], 10);
        for blocks in [false, true] {
            let art = AnimatedArt::from_bytes(&bytes)
                .unwrap()
                .width(4)
                .height(2)
                .color(true)
                .blocks(blocks)
                .color_mode(ImageColorMode::Ansi16)
                .dither(Dither::Atkinson)
                .color_distance(ColorDistance::Oklab);
            for index in 0..2 {
                let out = console.render_to_string(&art.render_frame(index).unwrap());
                assert!(!out.contains("38;2;") && !out.contains("48;2;"), "{out:?}");
                assert!(!out.contains("38;5;") && !out.contains("48;5;"), "{out:?}");
            }
            // The crimson frame reads as bright red, the azure one as blue.
            let first = console.render_to_string(&art.render_frame(0).unwrap());
            assert!(first.contains("91"), "{first:?}");
        }
        // Truecolor, the default, leaves frames as they were.
        let plain = AnimatedArt::from_bytes(&bytes)
            .unwrap()
            .width(4)
            .color(true);
        let explicit = AnimatedArt::from_bytes(&bytes)
            .unwrap()
            .width(4)
            .color(true)
            .color_mode(ImageColorMode::TrueColor);
        assert_eq!(
            console.render_to_string(&plain.render_frame(1).unwrap()),
            console.render_to_string(&explicit.render_frame(1).unwrap())
        );
    }

    #[test]
    fn repeat_multiplies_the_duration() {
        let bytes = make_gif(&[[0, 0, 0], [255, 255, 255]], 50);
        let art = AnimatedArt::from_bytes(&bytes).expect("decodes");
        assert_eq!(art.passes(), Some(1));
        assert_eq!(art.clone_repeat(Repeat::Times(3)).passes(), Some(3));
        assert_eq!(art.clone_repeat(Repeat::Forever).passes(), None);
    }

    impl AnimatedArt {
        /// Test helper: the builder consumes `self`, but these assertions want
        /// to vary only the repeat mode.
        fn clone_repeat(&self, repeat: Repeat) -> AnimatedArt {
            AnimatedArt {
                frames: Vec::new(),
                width: self.width,
                height: self.height,
                ramp: self.ramp.clone(),
                invert: self.invert,
                color: self.color,
                blocks: self.blocks,
                color_mode: self.color_mode,
                dither: self.dither,
                distance: self.distance,
                repeat,
                min_delay: self.min_delay,
            }
        }
    }
}
