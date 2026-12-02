//! Real pixels in the terminal, via the Sixel graphics protocol.
//!
//! Block rendering ([`BlockArt`](crate::block::BlockArt)) is bounded by the
//! character grid: one cell can carry two colours, so a photograph arrives
//! posterised no matter how much colour the terminal supports. Sixel sidesteps
//! the grid entirely — the terminal allocates a raster area and paints
//! individual pixels into it.
//!
//! Encoding is [`icy_sixel`], a pure-Rust encoder. The alternative wrappers
//! around `libsixel` pull a C library, which is a build problem on Windows —
//! precisely where this matters most, since Windows Terminal 1.22+ supports
//! Sixel out of the box.
//!
//! # Support is not reliably detectable
//!
//! The correct probe is a DA1 query (`ESC [ c`) whose reply lists `4` when
//! Sixel is available — but that needs a round trip on a tty, which is not
//! available when output is piped, and terminals that ignore the query leave
//! you waiting. [`is_probably_supported`] is therefore a **heuristic over
//! environment variables**, and it will be wrong somewhere. That is exactly why
//! the CLI exposes an explicit picker rather than trusting detection: when the
//! guess is wrong, the user overrides it.

use crate::image_color::{palette_rgb, preprocess};
use crate::{ColorDistance, Dither, ImageColorMode};
use image::{DynamicImage, GenericImageView, imageops::FilterType};
use rich::console::{Console, ConsoleOptions};
use rich::protocol::Renderable;
use rich::segment::Segment;

/// Assumed size of a character cell in pixels, used to convert a width in
/// columns into a width in pixels.
///
/// The terminal knows the real figure and will not tell us without a `CSI 16 t`
/// query, so this is a conventional default (8×16 is the classic VGA cell, and
/// most terminal fonts sit near it). Being slightly off changes how much of the
/// line the image spans, not whether it renders.
pub const DEFAULT_CELL_PX: (u32, u32) = (8, 16);

/// Largest raster, in pixels, that [`SixelArt::encode`] will produce: 16 Mpx,
/// the same cap [`ImageArt`](crate::ImageArt)'s fitting applies. A tall, thin
/// image asked to fill a wide terminal would otherwise scale to hundreds of
/// megapixels (gigabytes of RGBA) before a byte is written.
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;

/// Largest repeat count (`!n`) a Sixel decoder accepts in one introducer.
const SIXEL_REPEAT_MAX: usize = 65_535;

/// An image rendered as Sixel graphics.
#[must_use = "builder methods return a new value; it does nothing until it is rendered or used"]
pub struct SixelArt {
    image: DynamicImage,
    /// Target width in terminal columns; pixels are derived from it.
    columns: Option<usize>,
    max_rows: Option<usize>,
    cell_px: (u32, u32),
    max_colors: u16,
    color_mode: ImageColorMode,
    dither: Dither,
    distance: ColorDistance,
    /// Keep transparency as `ImageBackground::TerminalDefault` defines it:
    /// pixels at or over half opacity show their own colour.
    transparent: bool,
}

impl SixelArt {
    /// Sixel art of `image`, at the width it is rendered to.
    pub fn new(image: DynamicImage) -> Self {
        Self {
            image,
            columns: None,
            max_rows: None,
            cell_px: DEFAULT_CELL_PX,
            // 256 is the Sixel maximum and what a photographic image wants.
            max_colors: 256,
            color_mode: ImageColorMode::TrueColor,
            dither: Dither::None,
            distance: ColorDistance::Rgb,
            transparent: false,
        }
    }

    /// Sixel art of the image at `path`, or the decoder's error.
    pub fn from_path(path: impl AsRef<std::path::Path>) -> Result<Self, image::ImageError> {
        Ok(Self::new(image::open(path)?))
    }

    /// Render this many columns wide instead of filling the console.
    pub fn width(mut self, columns: usize) -> Self {
        self.columns = Some(columns);
        self
    }

    /// Cap the height in character rows, preserving the aspect ratio.
    pub fn height(mut self, rows: usize) -> Self {
        self.max_rows = Some(rows);
        self
    }

    /// Override the assumed character-cell size in pixels.
    pub fn cell_px(mut self, width: u32, height: u32) -> Self {
        self.cell_px = (width.max(1), height.max(1));
        self
    }

    /// Palette size, 2–256. Fewer colours means a shorter escape sequence.
    pub fn max_colors(mut self, colors: u16) -> Self {
        self.max_colors = colors.clamp(2, 256);
        self
    }

    /// Quantize to a fixed palette (ANSI256, ANSI16 or grayscale) instead of
    /// letting the encoder choose up to [`max_colors`](Self::max_colors)
    /// adaptive colours. The raster is snapped to the palette (and dithered)
    /// exactly as the text backends do, then encoded with exactly those
    /// colours; pixels under half opacity stay transparent. Truecolor (the
    /// default) keeps the adaptive encoder and its output unchanged.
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

    /// Show pixels at or over half opacity in their own colour rather than
    /// darkened by their alpha when quantizing to a reduced palette; those
    /// under half opacity stay transparent either way.
    pub(crate) fn keep_transparency(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// Target size in **pixels** for the given available width in columns, or
    /// `None` when it overflows or exceeds [`MAX_PIXELS`].
    pub(crate) fn checked_pixel_size(&self, available: usize) -> Option<(u32, u32)> {
        let (iw, ih) = self.image.dimensions();
        if iw == 0 || ih == 0 {
            return Some((1, 1));
        }
        let columns = u64::try_from(self.columns.unwrap_or(available).max(1)).ok()?;
        let mut px_w = columns.checked_mul(u64::from(self.cell_px.0))?;
        let mut px_h = px_w.checked_mul(u64::from(ih))? / u64::from(iw);

        if let Some(rows) = self.max_rows {
            let cap = u64::try_from(rows.max(1))
                .ok()?
                .checked_mul(u64::from(self.cell_px.1))?;
            if px_h > cap {
                px_w = px_w.checked_mul(cap)? / px_h;
                px_h = cap;
            }
        }
        let (w, h) = (px_w.max(1), px_h.max(1));
        if w.checked_mul(h)? > MAX_PIXELS {
            return None;
        }
        Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
    }

    /// The Sixel escape sequence for this image, or `None` if encoding failed
    /// or the raster would exceed [`MAX_PIXELS`] (checked before resizing).
    ///
    /// Failure is not worth propagating to a renderable: the caller has already
    /// chosen Sixel, and the useful response is to fall back to blocks.
    pub fn encode(&self, available: usize) -> Option<String> {
        let (w, h) = self.checked_pixel_size(available)?;
        let mut scaled = self
            .image
            .resize_exact(w, h, FilterType::Lanczos3)
            .to_rgba8();
        if self.color_mode != ImageColorMode::TrueColor {
            let kept = crate::image_art::clear_mask(&mut scaled, self.transparent);
            let transparent: Vec<bool> = match &kept {
                Some(clear) => clear.clone(),
                None => scaled.pixels().map(|p| p.0[3] < 128).collect(),
            };
            let indices = preprocess(
                &mut scaled,
                self.color_mode,
                self.dither,
                self.distance,
                kept.as_deref(),
            )?;
            let pixels: Vec<Option<u8>> = indices
                .into_iter()
                .zip(transparent)
                .map(|(index, clear)| (!clear).then_some(index))
                .collect();
            return encode_indexed(&pixels, w as usize, h as usize);
        }
        encode_rgba(scaled.as_raw(), w as usize, h as usize, self.max_colors)
    }

    /// The Sixel escape for this image fitted to exactly `cols × rows` cells
    /// of the [`cell_px`](Self::cell_px) size (its aspect ratio kept, the
    /// margins transparent), with no line break: to sit inside a line, wrap
    /// it with [`crate::graphics::overlay`], which saves the cursor before the
    /// cells it covers and restores it after drawing. `None` when encoding
    /// fails.
    pub fn encode_cells(&self, cols: usize, rows: usize) -> Option<String> {
        let cell = crate::graphics::CellPixels::new(self.cell_px.0, self.cell_px.1);
        let fitted = crate::graphics::fit_to_cells(&self.image, cols, rows, cell);
        let (w, h) = fitted.dimensions();
        if u64::from(w) * u64::from(h) > MAX_PIXELS {
            return None;
        }
        encode_rgba(fitted.as_raw(), w as usize, h as usize, self.max_colors)
    }
}

/// Encode `rgba`, a `width` x `height` raster of RGBA bytes, as Sixel in
/// up to `max_colors` colours (2 to 256). A picture of that many colours
/// or fewer (pixel art, a plot, an emulator's screen, a picture scaled
/// with nearest-neighbour sampling) keeps its exact colours: its palette
/// is its own colours, through [`encode_palette`]. One of more is
/// quantized by the adaptive encoder. Pixels under half opacity are
/// transparent either way. What [`SixelArt::encode`] and
/// [`SixelArt::encode_cells`] use. `None` when `rgba` is not
/// `width * height * 4` bytes, the raster is past [`MAX_PIXELS`], or the
/// encoder fails.
///
/// ```
/// use rich_art::sixel::encode_rgba;
///
/// // Two colours: drawn with exactly those two registers.
/// let rgba = [18, 52, 86, 255, 250, 128, 0, 255];
/// let sixel = encode_rgba(&rgba, 2, 1, 256).unwrap();
/// assert!(sixel.contains("#0;2;7;20;34#1;2;98;50;0"));
/// ```
pub fn encode_rgba(rgba: &[u8], width: usize, height: usize, max_colors: u16) -> Option<String> {
    let area = width.checked_mul(height)?;
    if area.checked_mul(4)? != rgba.len() || area as u64 > MAX_PIXELS {
        return None;
    }
    let max_colors = max_colors.clamp(2, 256);
    // The adaptive encoder's rule: under half opacity is transparent.
    let pixels: Vec<[u8; 4]> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| [r, g, b, if a < 128 { 0 } else { 255 }])
        .collect();
    if let Some((indices, palette)) = index_exact(&pixels)
        && palette.len() <= usize::from(max_colors)
    {
        return encode_palette(&indices, &palette, width, height);
    }
    let opts = icy_sixel::EncodeOptions {
        max_colors,
        ..Default::default()
    };
    icy_sixel::sixel_encode(rgba, width, height, &opts).ok()
}

/// Encode a raster of fixed-palette indices (`None` = transparent) as Sixel,
/// or `None` when `pixels` is not `width * height` long or the raster exceeds
/// [`MAX_PIXELS`]: [`encode_palette`] over the 256-colour ANSI palette.
pub(crate) fn encode_indexed(pixels: &[Option<u8>], width: usize, height: usize) -> Option<String> {
    let ansi: Vec<[u8; 3]> = (0..=255).map(palette_rgb).collect();
    encode_palette(pixels, &ansi, width, height)
}

/// Encode `indices`, a `width` x `height` raster of indices into `palette`
/// (`None` is transparent), as Sixel with exactly those colours: no
/// quantizing, no resampling. A frame that has 256 colours or fewer
/// already (pixel art, an emulator's screen, an indexed PNG or GIF frame,
/// a plot in a few colours) is drawn as it is, quickly.
///
/// Each register is the index itself, defined once with its colour in
/// whole percent (Sixel's precision). Pixels left `None` are never set,
/// so they show what was there (`P2=1`); the raster attributes give the
/// size and square pixels. Runs longer than a decoder's repeat maximum
/// are split. `None` when `indices` is not `width * height` long, the
/// raster is past [`MAX_PIXELS`], or an index is past the palette's end.
///
/// ```
/// use rich_art::sixel::encode_palette;
///
/// let palette = [[0x12, 0x34, 0x56], [255, 255, 255]];
/// let indices = [Some(0), Some(1), None, Some(0)];
/// let sixel = encode_palette(&indices, &palette, 2, 2).unwrap();
/// assert!(sixel.starts_with("\x1bP9;1;0q\"1;1;2;2#0;2;7;20;34#1;2;100;100;100"));
/// assert!(encode_palette(&[Some(2)], &palette, 1, 1).is_none());
/// ```
pub fn encode_palette(
    indices: &[Option<u8>],
    palette: &[[u8; 3]],
    width: usize,
    height: usize,
) -> Option<String> {
    use std::fmt::Write;
    let pixels = indices;
    let area = width.checked_mul(height)?;
    if area != pixels.len() || area as u64 > MAX_PIXELS {
        return None;
    }
    let mut seen = [false; 256];
    pixels
        .iter()
        .flatten()
        .for_each(|&i| seen[usize::from(i)] = true);
    let used: Vec<u8> = (0..=255u8).filter(|&i| seen[usize::from(i)]).collect();
    if used
        .last()
        .is_some_and(|&i| usize::from(i) >= palette.len())
    {
        return None;
    }
    let mut out = format!("\x1bP9;1;0q\"1;1;{width};{height}");
    let percent = |v: u8| (u32::from(v) * 100 + 127) / 255;
    for &index in &used {
        let [r, g, b] = palette[usize::from(index)];
        let _ = write!(
            out,
            "#{index};2;{};{};{}",
            percent(r),
            percent(g),
            percent(b)
        );
    }
    // Write `len` columns of `bits` for the current colour. Decoders cap a
    // repeat count at 65 535 (icy_sixel rejects anything larger), so a longer
    // run is written in pieces.
    let write_run = |out: &mut String, bits: u8, len: usize| {
        let glyph = char::from(63 + bits);
        let mut left = len;
        while left > 0 {
            let piece = left.min(SIXEL_REPEAT_MAX);
            if piece > 3 {
                let _ = write!(out, "!{piece}{glyph}");
            } else {
                (0..piece).for_each(|_| out.push(glyph));
            }
            left -= piece;
        }
    };
    // One pass over each band collects, per colour, the columns it touches
    // and their six-pixel bit patterns, so the work is proportional to the
    // pixels rather than to pixels times colours. Storage is bounded by six
    // entries per column.
    let bands = height.div_ceil(6);
    let mut columns: Vec<Vec<(usize, u8)>> = vec![Vec::new(); 256];
    for band in 0..bands {
        columns.iter_mut().for_each(Vec::clear);
        let rows = band * 6..(band * 6 + 6).min(height);
        for x in 0..width {
            let mut cell = [(0u8, 0u8); 6];
            let mut count = 0;
            for (dy, y) in rows.clone().enumerate() {
                let Some(index) = pixels[y * width + x] else {
                    continue;
                };
                match cell[..count].iter_mut().find(|(i, _)| *i == index) {
                    Some((_, bits)) => *bits |= 1 << dy,
                    None => {
                        cell[count] = (index, 1 << dy);
                        count += 1;
                    }
                }
            }
            for &(index, bits) in &cell[..count] {
                columns[index as usize].push((x, bits));
            }
        }
        let mut first = true;
        for &index in &used {
            // Trailing empty columns need no characters at all, and a colour
            // absent from this band needs none either.
            let entries = &columns[index as usize];
            if entries.is_empty() {
                continue;
            }
            if !first {
                out.push('$');
            }
            first = false;
            let _ = write!(out, "#{index}");
            // Merge equal neighbours (including the empty gaps between
            // entries) into maximal runs.
            let (mut run_bits, mut run_len, mut next_x) = (0u8, 0usize, 0usize);
            for &(x, bits) in entries {
                for (segment_bits, segment_len) in [(0, x - next_x), (bits, 1)] {
                    if segment_len == 0 {
                        continue;
                    }
                    if segment_bits == run_bits {
                        run_len += segment_len;
                    } else {
                        write_run(&mut out, run_bits, run_len);
                        (run_bits, run_len) = (segment_bits, segment_len);
                    }
                }
                next_x = x + 1;
            }
            write_run(&mut out, run_bits, run_len);
        }
        if band + 1 < bands {
            out.push('-');
        }
    }
    out.push_str("\x1b\\");
    Some(out)
}

/// The colours of `rgba` as indices into a palette of them, in the order
/// first seen, for [`encode_palette`]: `None` when it has more than 256
/// colours. A pixel with alpha 0 is `None` (transparent); any other alpha
/// is opaque.
///
/// ```
/// use rich_art::sixel::index_exact;
///
/// let (indices, palette) = index_exact(&[[9, 9, 9, 255], [0, 0, 0, 0], [9, 9, 9, 255]]).unwrap();
/// assert_eq!(indices, [Some(0), None, Some(0)]);
/// assert_eq!(palette, [[9, 9, 9]]);
/// ```
#[allow(clippy::type_complexity)]
pub fn index_exact(rgba: &[[u8; 4]]) -> Option<(Vec<Option<u8>>, Vec<[u8; 3]>)> {
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut index_of: std::collections::HashMap<[u8; 3], u8> = std::collections::HashMap::new();
    let mut indices = Vec::with_capacity(rgba.len());
    let mut last: Option<([u8; 3], u8)> = None;
    for &[r, g, b, a] in rgba {
        if a == 0 {
            indices.push(None);
            continue;
        }
        let colour = [r, g, b];
        let index = match last {
            Some((c, i)) if c == colour => i,
            _ => match index_of.get(&colour) {
                Some(&i) => i,
                None => {
                    let i = u8::try_from(palette.len()).ok()?;
                    palette.push(colour);
                    index_of.insert(colour, i);
                    i
                }
            },
        };
        last = Some((colour, index));
        indices.push(Some(index));
    }
    Some((indices, palette))
}

impl Renderable for SixelArt {
    fn rich_render(&self, _console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        match self.encode(options.max_width) {
            // A control segment: the console must neither measure this as text
            // (it is thousands of characters wide) nor wrap it. The terminal
            // advances the cursor itself once it has drawn the raster.
            Some(sixel) => vec![Segment::control(sixel), Segment::line()],
            None => Vec::new(),
        }
    }
}

/// A best-effort guess at whether the terminal renders Sixel.
///
/// **A heuristic, not a probe.** The reliable test is a DA1 query, which needs
/// a tty round trip. Callers should treat this as a default that the user can
/// override, never as a fact.
///
/// Two variables override the guess. `RICH_GRAPHICS` names the graphics
/// protocol (`sixel` forces Sixel on; `none`, `kitty` or `iterm` turn it off)
/// and wins when set to one of those. Otherwise `RICH_SIXEL` (`1`/`true`/`yes`/
/// `on` or `0`/`false`/`no`/`off`) forces it either way. These are the same
/// rules `rich-ext`'s capability detection follows. Unrecognised values are
/// ignored.
pub fn is_probably_supported() -> bool {
    guess_support(
        std::env::var("RICH_GRAPHICS").ok().as_deref(),
        std::env::var("RICH_SIXEL").ok().as_deref(),
        std::env::var_os("WT_SESSION").is_some(),
        std::env::var("TERM").ok().as_deref(),
        std::env::var("TERM_PROGRAM").ok().as_deref(),
    )
}

/// The heuristic itself, over its inputs rather than over the environment —
/// so it can be tested without mutating process state (which is `unsafe` in
/// this edition, and racy across threads besides).
pub(crate) fn guess_support(
    graphics_var: Option<&str>,
    override_var: Option<&str>,
    windows_terminal: bool,
    term: Option<&str>,
    term_program: Option<&str>,
) -> bool {
    // Explicit opt-out/opt-in first: whatever we guess, the user wins.
    let normalized = |value: Option<&str>| value.map(|v| v.trim().to_ascii_lowercase());
    match normalized(graphics_var).as_deref() {
        Some("sixel") => return true,
        Some("none" | "0" | "no" | "off" | "false" | "kitty" | "iterm" | "iterm2") => return false,
        _ => {}
    }
    match normalized(override_var).as_deref() {
        Some("0" | "false" | "no" | "off") => return false,
        Some("1" | "true" | "yes" | "on") => return true,
        _ => {}
    }

    // Windows Terminal has supported Sixel since 1.22 and sets WT_SESSION. It
    // does not publish its version in the environment, so this accepts older
    // 1.x releases too and renders nothing there — the picker is the remedy.
    if windows_terminal {
        return true;
    }

    if let Some(term) = term {
        let term = term.to_ascii_lowercase();
        if term.contains("sixel") || term.contains("mlterm") || term.contains("foot") {
            return true;
        }
    }
    if let Some(program) = term_program {
        let program = program.to_ascii_lowercase();
        if program.contains("wezterm") || program.contains("mintty") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn solid(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb([200, 40, 90])))
    }

    /// Decode a Sixel sequence back to RGBA pixels.
    fn decode(sixel: &str) -> icy_sixel::SixelImage {
        icy_sixel::SixelImage::decode(sixel.as_bytes()).expect("decodes")
    }

    #[test]
    fn indexed_encoding_round_trips_exact_palette_colours() {
        // Two stripes of ANSI16 red (1) and blue (4), a transparent pixel, and
        // an odd height so the last band is partial.
        let (w, h) = (5, 7);
        let pixels: Vec<Option<u8>> = (0..w * h)
            .map(|i| match (i % w, i / w) {
                (0, 0) => None,
                (_, y) if y < 3 => Some(1),
                _ => Some(4),
            })
            .collect();
        let sixel = encode_indexed(&pixels, w, h).expect("valid raster");
        assert!(sixel.starts_with("\x1bP9;1;0q\"1;1;5;7#1;2;67;0;0#4;2;0;0;67#1"));
        assert!(sixel.ends_with("\x1b\\"));
        let image = decode(&sixel);
        // Decoders pad the last band to six rows; the padding is never set.
        assert_eq!((image.width, image.height), (w, h.div_ceil(6) * 6));
        let rgba = |x: usize, y: usize| {
            let i = (y * w + x) * 4;
            [
                image.pixels[i],
                image.pixels[i + 1],
                image.pixels[i + 2],
                image.pixels[i + 3],
            ]
        };
        assert_eq!(rgba(0, 0)[3], 0, "unset pixels stay transparent");
        assert_eq!(rgba(1, 0), [171, 0, 0, 255]);
        assert_eq!(rgba(4, 6), [0, 0, 171, 255]);
        assert!((h..image.height).all(|y| (0..w).all(|x| rgba(x, y)[3] == 0)));
        // A run longer than three uses the repeat introducer.
        assert!(sixel.contains("!5"), "{sixel:?}");
    }

    #[test]
    fn a_reduced_palette_encodes_only_its_own_colours() {
        let gradient = DynamicImage::ImageRgb8(RgbImage::from_fn(40, 24, |x, y| {
            Rgb([(x * 6) as u8, (y * 10) as u8, 128])
        }));
        for (mode, dither) in [
            (ImageColorMode::Ansi16, Dither::None),
            (ImageColorMode::Ansi16, Dither::Atkinson),
            (ImageColorMode::Grayscale, Dither::FloydSteinberg),
            (ImageColorMode::Ansi256, Dither::Bayer4x4),
        ] {
            let art = SixelArt::new(gradient.clone()).width(5).color_processing(
                mode,
                dither,
                ColorDistance::Rgb,
            );
            let sixel = art.encode(5).expect("encodes");
            assert_eq!(sixel, art.encode(5).unwrap(), "deterministic");
            let image = decode(&sixel);
            // Sixel stores whole percents, so compare after the same rounding.
            let allowed: Vec<[u8; 3]> = (0..=255u8)
                .filter(|&i| match mode {
                    ImageColorMode::Ansi16 => i < 16,
                    ImageColorMode::Grayscale => i == 16 || i >= 231,
                    _ => i >= 16,
                })
                .map(|i| {
                    palette_rgb(i).map(|v| {
                        let percent = (u32::from(v) * 100 + 127) / 255;
                        ((percent * 255 + 50) / 100) as u8
                    })
                })
                .collect();
            for pixel in image.pixels.chunks(4) {
                let rgb = [pixel[0], pixel[1], pixel[2]];
                assert!(allowed.contains(&rgb), "{mode:?} {dither:?}: {rgb:?}");
            }
        }
    }

    /// The colour a Sixel decoder shows for `v`, stored in whole percent.
    fn through_percent(v: u8) -> u8 {
        let percent = (u32::from(v) * 100 + 127) / 255;
        ((percent * 255 + 50) / 100) as u8
    }

    /// The colour registers a Sixel sequence defines (`#n;2;r;g;b`).
    fn registers(sixel: &str) -> usize {
        sixel
            .split('#')
            .skip(1)
            .filter(|part| {
                let digits = part.chars().take_while(char::is_ascii_digit).count();
                digits > 0 && part[digits..].starts_with(";2;")
            })
            .count()
    }

    #[test]
    fn a_picture_of_few_colours_keeps_its_exact_palette() {
        // 200 colours, none of them ANSI's, at its own size (5 columns of
        // 8 px is 40 px), so nothing is resampled.
        let picture = RgbImage::from_fn(40, 24, |x, y| {
            let i = (y * 40 + x) % 200;
            Rgb([(i * 7 % 256) as u8 | 1, (i * 13 % 256) as u8, 255 - i as u8])
        });
        let art = SixelArt::new(DynamicImage::ImageRgb8(picture.clone())).width(5);
        let sixel = art.encode(5).expect("encodes");
        let rgba = DynamicImage::ImageRgb8(picture.clone()).to_rgba8();
        assert_eq!(Some(sixel.clone()), encode_rgba(rgba.as_raw(), 40, 24, 256));
        assert_eq!(registers(&sixel), 200, "one register a colour");
        let image = decode(&sixel);
        assert_eq!((image.width, image.height), (40, 24));
        for (i, pixel) in picture.pixels().enumerate() {
            let want = pixel.0.map(through_percent);
            assert_eq!(image.pixels[i * 4..i * 4 + 3], want, "pixel {i}");
            assert_eq!(image.pixels[i * 4 + 3], 255);
        }
        // In cells too, its margins transparent.
        let cells = SixelArt::new(DynamicImage::ImageRgb8(picture))
            .cell_px(8, 12)
            .encode_cells(5, 3)
            .expect("encodes");
        let image = decode(&cells);
        assert_eq!((image.width, image.height), (40, 36));
        assert_eq!(image.pixels[3], 0, "the top margin is transparent");
        assert_eq!(
            image.pixels[(6 * 40) * 4..(6 * 40) * 4 + 3],
            [1, 0, 255].map(through_percent)
        );
    }

    #[test]
    fn transparency_is_kept_by_the_exact_palette() {
        let rgba = [9, 9, 9, 255, 0, 0, 0, 0, 200, 0, 0, 127, 1, 2, 3, 128];
        let sixel = encode_rgba(&rgba, 4, 1, 256).expect("encodes");
        assert_eq!(registers(&sixel), 2, "under half opacity is clear");
        let image = decode(&sixel);
        let alpha: Vec<u8> = image.pixels.chunks(4).take(4).map(|p| p[3]).collect();
        assert_eq!(alpha, [255, 0, 0, 255]);
        assert!(encode_rgba(&rgba[..12], 4, 1, 256).is_none(), "short");
    }

    #[test]
    fn more_colours_than_the_palette_fall_back_to_the_adaptive_encoder() {
        // 960 colours: past Sixel's 256 registers.
        let gradient = RgbImage::from_fn(40, 24, |x, y| Rgb([(x * 6) as u8, (y * 10) as u8, 128]));
        let rgba = DynamicImage::ImageRgb8(gradient).to_rgba8();
        let adaptive = icy_sixel::sixel_encode(
            rgba.as_raw(),
            40,
            24,
            &icy_sixel::EncodeOptions {
                max_colors: 256,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(encode_rgba(rgba.as_raw(), 40, 24, 256), Some(adaptive));
        // Fewer colours than the picture has, but more than `max_colors`
        // allows: adaptive too.
        let few = &rgba.as_raw()[..40 * 4 * 3];
        let sixteen = icy_sixel::sixel_encode(
            few,
            40,
            3,
            &icy_sixel::EncodeOptions {
                max_colors: 16,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(encode_rgba(few, 40, 3, 16), Some(sixteen));
        assert_ne!(encode_rgba(few, 40, 3, 256), encode_rgba(few, 40, 3, 16));
    }

    #[test]
    fn truecolor_keeps_the_adaptive_encoder_byte_for_byte() {
        let art = SixelArt::new(solid(16, 16)).width(2);
        let explicit = SixelArt::new(solid(16, 16)).width(2).color_processing(
            ImageColorMode::TrueColor,
            Dither::None,
            ColorDistance::Rgb,
        );
        assert_eq!(art.encode(2), explicit.encode(2));
    }

    #[test]
    fn a_tall_thin_image_is_refused_before_resizing() {
        // 1x400 at 80 columns would be 640 x 256 000 px (164 Mpx, 650 MB of
        // RGBA): refused up front, so this stays instant and small.
        let tall = DynamicImage::ImageRgb8(RgbImage::from_pixel(1, 400, Rgb([9, 9, 9])));
        let started = std::time::Instant::now();
        assert!(SixelArt::new(tall.clone()).width(80).encode(80).is_none());
        let reduced = SixelArt::new(tall).width(80).color_processing(
            ImageColorMode::Ansi256,
            Dither::None,
            ColorDistance::Rgb,
        );
        assert!(reduced.encode(80).is_none());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn huge_column_counts_are_refused_not_wrapped() {
        // 536 870 912 * 8 is 2^32: it used to wrap to a 1-pixel-wide raster
        // in release builds (and overflow-panic in debug ones).
        let art = SixelArt::new(solid(2, 1)).width(536_870_912);
        assert!(art.encode(80).is_none());
        let art = SixelArt::new(solid(2, 1)).width(usize::MAX);
        assert!(art.encode(80).is_none());
    }

    #[test]
    fn rasters_up_to_the_cap_still_encode() {
        // 4096 x 4096 is exactly 16 Mpx; one more row is over.
        let art = SixelArt::new(solid(1, 1)).cell_px(4096, 1).height(4096);
        assert_eq!(art.checked_pixel_size(1), Some((4096, 4096)));
        let over = SixelArt::new(solid(4096, 4097)).cell_px(1, 1).width(4096);
        assert_eq!(over.checked_pixel_size(1), None);
    }

    #[test]
    fn runs_longer_than_the_repeat_maximum_are_split() {
        // Decoders cap a repeat count at 65 535; one 70 000-pixel run must be
        // written as two, or the row fails to decode.
        let (w, h) = (70_000, 6);
        let sixel = encode_indexed(&vec![Some(1); w * h], w, h).expect("valid");
        assert!(sixel.contains("!65535~!4465~"), "split runs");
        let image = decode(&sixel);
        assert_eq!((image.width, image.height), (w, h));
        assert!(
            image
                .pixels
                .chunks(4)
                .all(|p| p == [171, 0, 0, 255].as_slice())
        );
    }

    /// The per-colour, full-row encoder the single-pass one replaced, kept
    /// as the oracle (with the run splitting both share).
    fn encode_indexed_reference(pixels: &[Option<u8>], width: usize, height: usize) -> String {
        use std::fmt::Write;
        let used: std::collections::BTreeSet<u8> = pixels.iter().flatten().copied().collect();
        let mut out = format!("\x1bP9;1;0q\"1;1;{width};{height}");
        let percent = |v: u8| (u32::from(v) * 100 + 127) / 255;
        for &index in &used {
            let [r, g, b] = palette_rgb(index);
            let _ = write!(
                out,
                "#{index};2;{};{};{}",
                percent(r),
                percent(g),
                percent(b)
            );
        }
        let bands = height.div_ceil(6);
        let mut row = vec![0u8; width];
        for band in 0..bands {
            let mut first = true;
            for &index in &used {
                row.fill(0);
                for (dy, y) in (band * 6..(band * 6 + 6).min(height)).enumerate() {
                    for (x, bits) in row.iter_mut().enumerate() {
                        if pixels[y * width + x] == Some(index) {
                            *bits |= 1 << dy;
                        }
                    }
                }
                let Some(end) = row.iter().rposition(|&bits| bits != 0) else {
                    continue;
                };
                if !first {
                    out.push('$');
                }
                first = false;
                let _ = write!(out, "#{index}");
                let mut x = 0;
                while x <= end {
                    let bits = row[x];
                    let run = row[x..=end].iter().take_while(|&&b| b == bits).count();
                    let glyph = char::from(63 + bits);
                    let mut left = run;
                    while left > 0 {
                        let piece = left.min(SIXEL_REPEAT_MAX);
                        if piece > 3 {
                            let _ = write!(out, "!{piece}{glyph}");
                        } else {
                            (0..piece).for_each(|_| out.push(glyph));
                        }
                        left -= piece;
                    }
                    x += run;
                }
            }
            if band + 1 < bands {
                out.push('-');
            }
        }
        out.push_str("\x1b\\");
        out
    }

    #[test]
    fn single_pass_encoding_matches_the_reference_byte_for_byte() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        for (w, h, colours, holes) in [
            (1, 1, 1, 0),
            (5, 7, 2, 3),
            (17, 13, 4, 5),
            (40, 25, 240, 10),
            (64, 12, 3, 2),
            (9, 30, 256, 0),
            (70_000, 6, 1, 0),
        ] {
            // Runs of a colour (so repeats occur), with some holes.
            let mut pixels = Vec::with_capacity(w * h);
            let mut current = Some(0u8);
            for _ in 0..w * h {
                if next(8) == 0 {
                    current = if holes > 0 && next(holes + 1) == 0 {
                        None
                    } else {
                        Some(next(colours) as u8)
                    };
                }
                pixels.push(current);
            }
            assert_eq!(
                encode_indexed(&pixels, w, h).expect("valid"),
                encode_indexed_reference(&pixels, w, h),
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn a_palette_of_ones_own_encodes_exactly_and_validates() {
        // 3x7 in two colours, one not in the ANSI palette.
        let palette = [[0x12, 0x34, 0x56], [250, 128, 0]];
        let (w, h) = (3, 7);
        let indices: Vec<Option<u8>> = (0..w * h).map(|i| Some(u8::from(i % 2 == 1))).collect();
        let sixel = encode_palette(&indices, &palette, w, h).expect("valid");
        // The bytes rs-rich-doom's own encoder made (its `sixel_indexed`),
        // but for P1, which the raster attributes override: 9 here as in
        // every encoder in this crate, 0 there.
        assert_eq!(
            sixel,
            "\x1bP9;1;0q\"1;1;3;7#0;2;7;20;34#1;2;98;50;0\
             #0TiT$#1iTi-#0@?@$#1?@\x1b\\"
        );
        let image = decode(&sixel);
        assert_eq!((image.width, image.height), (w, h.div_ceil(6) * 6));
        let near = |got: u8, want: u8| (i16::from(got) - i16::from(want)).abs() <= 3;
        for (i, index) in indices.iter().enumerate() {
            let [r, g, b] = palette[usize::from(index.unwrap())];
            let p = &image.pixels[i * 4..i * 4 + 4];
            assert!(
                near(p[0], r) && near(p[1], g) && near(p[2], b) && p[3] == 255,
                "{i}: {p:?}"
            );
        }
        // Unset pixels stay unset.
        let holes = encode_palette(&[None, Some(1), None, Some(0)], &palette, 2, 2).unwrap();
        assert!(holes.starts_with("\x1bP9;1;0q"), "P2=1");
        assert_eq!(decode(&holes).pixels[3], 0);
        // An index past the palette, a short raster, past the cap.
        assert!(encode_palette(&[Some(2)], &palette, 1, 1).is_none());
        assert!(encode_palette(&[Some(0); 5], &palette, 3, 2).is_none());
        assert!(encode_palette(&[], &palette, 4097, 4096).is_none());
        // A long run is split.
        let long = encode_palette(&vec![Some(1); 70_000 * 6], &palette, 70_000, 6).unwrap();
        assert!(long.contains("!65535~!4465~"), "split runs");
    }

    #[test]
    fn exact_indexing_keeps_up_to_256_colours() {
        let rgba: Vec<[u8; 4]> = (0..256u32)
            .map(|i| [i as u8, 0, 7, 255])
            .chain([[0, 0, 0, 0], [3, 0, 7, 255]])
            .collect();
        let (indices, palette) = index_exact(&rgba).expect("256 colours");
        assert_eq!(palette.len(), 256);
        assert_eq!(indices[256], None);
        assert_eq!(indices[257], Some(3));
        assert_eq!(palette[3], [3, 0, 7]);
        let mut more = rgba.clone();
        more.push([0, 1, 0, 255]);
        assert!(index_exact(&more).is_none());
    }

    #[test]
    fn indexed_encoding_validates_its_raster() {
        assert!(encode_indexed(&[Some(1); 6], 3, 2).is_some());
        assert!(encode_indexed(&[Some(1); 5], 3, 2).is_none(), "short");
        assert!(encode_indexed(&[], usize::MAX, 2).is_none(), "overflow");
        assert!(encode_indexed(&[], 4097, 4096).is_none(), "over the cap");
    }

    #[test]
    fn width_in_columns_becomes_width_in_pixels() {
        let art = SixelArt::new(solid(100, 50)).width(40).cell_px(8, 16);
        // 40 columns * 8 px, and the height follows the 2:1 aspect ratio.
        assert_eq!(art.checked_pixel_size(80), Some((320, 160)));
    }

    #[test]
    fn cell_encoding_is_exactly_the_cells_and_has_no_line_break() {
        let art = SixelArt::new(solid(100, 50)).cell_px(10, 20);
        let sixel = art.encode_cells(2, 1).expect("encodes");
        assert!(sixel.starts_with("\x1bP") && sixel.ends_with("\x1b\\"));
        assert!(!sixel.contains('\n'));
        let image = decode(&sixel);
        assert_eq!((image.width, image.height), (20, 20));
    }

    #[test]
    fn a_row_cap_shrinks_both_dimensions() {
        let art = SixelArt::new(solid(100, 400))
            .width(40)
            .height(10)
            .cell_px(8, 16);
        let (w, h) = art.checked_pixel_size(80).expect("small");
        assert_eq!(h, 160, "capped to 10 rows * 16 px");
        assert!(w < 320, "width must shrink with it, got {w}");
    }

    #[test]
    fn encodes_to_a_sixel_sequence() {
        let art = SixelArt::new(solid(32, 32)).width(8).cell_px(8, 16);
        let sixel = art.encode(80).expect("encoding a solid image should work");
        // DCS introducer and String Terminator bracket every Sixel payload.
        assert!(sixel.starts_with('\u{1b}'), "expected an escape sequence");
        assert!(sixel.contains('q'), "expected the Sixel DCS selector");
        assert!(sixel.ends_with('\\'), "expected a string terminator");
    }

    #[test]
    fn renders_as_a_control_segment_so_it_is_never_wrapped() {
        let console = Console::builder().width(80).build();
        let art = SixelArt::new(solid(32, 32)).width(8);
        // Through the public path, so this also proves the console does not
        // wrap or re-measure the payload on the way out.
        let segments = console.record_output(|c| c.print(&art));
        assert!(!segments.is_empty(), "expected output");
        assert!(
            segments.iter().any(|s| s.control && s.text.contains('q')),
            "the payload must be a control segment, or the console will \
             measure and wrap thousands of columns of escape data"
        );
    }

    #[test]
    fn the_override_beats_every_other_signal() {
        // Even inside Windows Terminal, an explicit "no" must win.
        assert!(!guess_support(None, Some("0"), true, None, None));
        // And an explicit "yes" must win in a terminal we would otherwise
        // assume knows nothing about Sixel.
        assert!(guess_support(None, Some("1"), false, Some("dumb"), None));
    }

    #[test]
    fn rich_graphics_selects_or_rules_out_sixel() {
        // As documented for the CLI: RICH_GRAPHICS=sixel forces it on...
        assert!(guess_support(
            Some("sixel"),
            None,
            false,
            Some("dumb"),
            None
        ));
        assert!(guess_support(Some(" SIXEL "), None, false, None, None));
        // ...and beats RICH_SIXEL, as in rich-ext's capability detection.
        assert!(guess_support(Some("sixel"), Some("0"), false, None, None));
        assert!(!guess_support(Some("kitty"), Some("1"), true, None, None));
        assert!(!guess_support(Some("none"), None, true, None, None));
        // An unrecognised value is ignored, not treated as "off".
        assert!(guess_support(Some("bogus"), Some("1"), false, None, None));
        assert!(guess_support(Some("bogus"), None, true, None, None));
        // RICH_SIXEL accepts the same boolean spellings as rich-ext.
        assert!(guess_support(None, Some("on"), false, None, None));
        assert!(!guess_support(None, Some("OFF"), true, None, None));
    }

    #[test]
    fn recognises_terminals_that_support_sixel() {
        assert!(
            guess_support(None, None, true, None, None),
            "Windows Terminal"
        );
        assert!(guess_support(None, None, false, Some("foot"), None), "foot");
        assert!(
            guess_support(None, None, false, Some("mlterm"), None),
            "mlterm"
        );
        assert!(
            guess_support(None, None, false, None, Some("WezTerm")),
            "WezTerm"
        );
    }

    #[test]
    fn assumes_no_support_when_nothing_says_otherwise() {
        assert!(!guess_support(
            None,
            None,
            false,
            Some("xterm-256color"),
            None
        ));
        assert!(!guess_support(None, None, false, None, None));
    }
}
