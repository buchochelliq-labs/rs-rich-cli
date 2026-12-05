//! Decoding pictures: one decoder, its [`DecodeLimits`], and its typed
//! [`DecodeError`].
//!
//! Every constructor that reads bytes or a file (`from_bytes`, `from_path`
//! on each renderable, [`Raster::decode`], [`Raster::open`],
//! [`Picture::decode`](crate::picture::Picture::decode)) goes through here
//! with the default limits; [`decode_with`] and [`open_with`] take the
//! caller's. A picture's size is checked from its header, before its pixels
//! are decoded, so a small file that claims a huge canvas costs nothing.
//!
//! Formats: PNG, JPEG, GIF and WebP always, AVIF with the `avif` feature
//! (which decodes through the C library libdav1d: leave it off where
//! pictures come from the network and native code is unwelcome on that
//! path). Another format may be added in a minor release; one is removed
//! only in a major. Formats a program's own `image` features add through
//! Cargo's feature unification may be read too, without that promise.
//!
//! ```
//! use rich_art::Raster;
//! use rich_art::decode::{DecodeError, DecodeLimits, decode_with};
//! use rich_art::graphics::encode_png;
//!
//! let png = encode_png(&Raster::filled(1, 1, [0, 0, 0, 255])).unwrap();
//! let raster = decode_with(&png, &DecodeLimits::default()).unwrap();
//! assert_eq!(raster.dimensions(), (1, 1));
//! // No pixels at all are allowed here.
//! let none = DecodeLimits::default().max_pixels(0);
//! assert!(matches!(decode_with(&png, &none), Err(DecodeError::TooLarge)));
//! ```

use std::error::Error;
use std::fmt;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use image::error::{ImageFormatHint, UnsupportedErrorKind};
use image::{DynamicImage, ImageError, ImageReader};

use crate::raster::Raster;

/// Bounds on one decode. [`Default`] holds the documented values; the
/// setters change one.
///
/// ```
/// use rich_art::decode::DecodeLimits;
///
/// let limits = DecodeLimits::default();
/// assert_eq!(limits.max_pixels, DecodeLimits::DEFAULT_MAX_PIXELS);
/// let page = limits.max_pixels(16 * 1024 * 1024).max_frames(240);
/// assert_eq!(page.max_frames, 240);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeLimits {
    /// The most pixels a picture (or an animation's canvas) may have,
    /// checked from its header before its pixels are decoded, and again
    /// before any full-size conversion of a picture built otherwise
    /// (`ImageArt`'s fitting and backgrounds, `diff`).
    pub max_pixels: u64,
    /// The most bytes a decode may allocate: a still picture's buffer, or
    /// an animation's frames together (four bytes a pixel each).
    pub max_bytes: u64,
    /// The most frames an animation may have.
    pub max_frames: usize,
}

impl DecodeLimits {
    /// The default pixel cap: 2²⁵ (33,554,432), which an 8K UHD frame
    /// (7680×4320) fits.
    pub const DEFAULT_MAX_PIXELS: u64 = 1 << 25;
    /// The default allocation cap: 512 MiB, `image`'s own default.
    pub const DEFAULT_MAX_BYTES: u64 = 512 * 1024 * 1024;
    /// The default frame cap: 4096.
    pub const DEFAULT_MAX_FRAMES: usize = 4096;

    /// Set `max_pixels`: the most pixels a picture may have.
    #[must_use]
    pub fn max_pixels(mut self, max_pixels: u64) -> Self {
        self.max_pixels = max_pixels;
        self
    }

    /// Set `max_bytes`: the most bytes a decode may allocate.
    #[must_use]
    pub fn max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Set `max_frames`: the most frames an animation may have.
    #[must_use]
    pub fn max_frames(mut self, max_frames: usize) -> Self {
        self.max_frames = max_frames;
        self
    }

    /// Whether a `width × height` picture is within `max_pixels`.
    pub(crate) fn allows(&self, width: u32, height: u32) -> bool {
        u64::from(width) * u64::from(height) <= self.max_pixels
    }

    /// These limits as `image`'s, for every decoder built here: neither
    /// side may exceed the pixel cap, and no allocation the byte cap.
    pub(crate) fn image_limits(&self) -> image::Limits {
        let side = u32::try_from(self.max_pixels).unwrap_or(u32::MAX);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(side);
        limits.max_image_height = Some(side);
        limits.max_alloc = Some(self.max_bytes);
        limits
    }

    /// Whether a `width × height` picture fits both the pixel cap and the
    /// byte cap at four bytes a pixel, read before any pixel is decoded.
    #[cfg_attr(not(feature = "animation"), allow(dead_code))]
    pub(crate) fn fits(&self, width: u32, height: u32) -> bool {
        self.allows(width, height)
            && (u64::from(width) * u64::from(height))
                .checked_mul(4)
                .is_some_and(|bytes| bytes <= self.max_bytes)
    }
}

impl Default for DecodeLimits {
    fn default() -> Self {
        DecodeLimits {
            max_pixels: Self::DEFAULT_MAX_PIXELS,
            max_bytes: Self::DEFAULT_MAX_BYTES,
            max_frames: Self::DEFAULT_MAX_FRAMES,
        }
    }
}

/// The error a decoder gave, kept as [`Error::source`].
type Source = Arc<dyn Error + Send + Sync>;

/// Why a picture could not be decoded.
///
/// The decoder's own error, where there is one, is [`Error::source`]; its
/// text is not part of the promise.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum DecodeError {
    /// The file could not be read.
    Io(Arc<std::io::Error>),
    /// The bytes are not a picture in a format this build recognises.
    Format(Source),
    /// A format this build recognises but cannot decode, or a feature of
    /// it the decoder does not support.
    Unsupported(Source),
    /// The picture is over the [`DecodeLimits`]: too many pixels, bytes or
    /// frames.
    TooLarge,
    /// The bytes are damaged or invalid for their format.
    Malformed(Source),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Io(error) => write!(f, "cannot read the picture: {error}"),
            DecodeError::Format(_) => f.write_str("not a picture in a format this build reads"),
            DecodeError::Unsupported(error) => write!(f, "unsupported picture: {error}"),
            DecodeError::TooLarge => f.write_str("the picture is larger than the decode limits"),
            DecodeError::Malformed(error) => write!(f, "damaged picture: {error}"),
        }
    }
}

impl Error for DecodeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            DecodeError::Io(error) => Some(&**error),
            DecodeError::Format(error)
            | DecodeError::Unsupported(error)
            | DecodeError::Malformed(error) => Some(&**error),
            DecodeError::TooLarge => None,
        }
    }
}

impl From<std::io::Error> for DecodeError {
    fn from(error: std::io::Error) -> DecodeError {
        DecodeError::Io(Arc::new(error))
    }
}

impl DecodeError {
    /// `image`'s error as ours (crate-private: `image` is not in the API).
    pub(crate) fn from_image(error: ImageError) -> DecodeError {
        match error {
            ImageError::IoError(error) => DecodeError::Io(Arc::new(error)),
            ImageError::Limits(_) => DecodeError::TooLarge,
            // No format recognised from the bytes, or from a file's
            // extension: not a picture this build reads. A recognised format
            // whose decoder is not compiled in is `Unsupported`.
            ImageError::Unsupported(ref unsupported)
                if matches!(
                    unsupported.kind(),
                    UnsupportedErrorKind::Format(
                        ImageFormatHint::Unknown | ImageFormatHint::PathExtension(_)
                    )
                ) =>
            {
                DecodeError::Format(Arc::new(error))
            }
            ImageError::Unsupported(_) => DecodeError::Unsupported(Arc::new(error)),
            other => DecodeError::Malformed(Arc::new(other)),
        }
    }
}

/// Decode a still picture from bytes within `limits` (an animation's first
/// frame). The format is recognised from the bytes.
pub fn decode_with(bytes: &[u8], limits: &DecodeLimits) -> Result<Raster, DecodeError> {
    let reader = || -> Result<ImageReader<Cursor<&[u8]>>, DecodeError> {
        let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        reader.limits(limits.image_limits());
        Ok(reader)
    };
    let (width, height) = reader()?
        .into_dimensions()
        .map_err(DecodeError::from_image)?;
    if !limits.allows(width, height) {
        return Err(DecodeError::TooLarge);
    }
    Ok(Raster::from_dynamic(
        reader()?.decode().map_err(DecodeError::from_image)?,
    ))
}

/// Decode a still picture from a file within `limits`. The format is
/// recognised from the file's extension, as `image::open` does.
pub fn open_with(path: impl AsRef<Path>, limits: &DecodeLimits) -> Result<Raster, DecodeError> {
    let path = path.as_ref();
    let reader = || -> Result<_, DecodeError> {
        let mut reader = ImageReader::open(path)?;
        reader.limits(limits.image_limits());
        Ok(reader)
    };
    let (width, height) = reader()?
        .into_dimensions()
        .map_err(DecodeError::from_image)?;
    if !limits.allows(width, height) {
        return Err(DecodeError::TooLarge);
    }
    Ok(Raster::from_dynamic(
        reader()?.decode().map_err(DecodeError::from_image)?,
    ))
}

/// A decoded image as the renderers hold it, within the default limits.
pub(crate) fn decode_default(bytes: &[u8]) -> Result<Arc<DynamicImage>, DecodeError> {
    Raster::decode(bytes).map(Raster::into_shared)
}

/// A file decoded as the renderers hold it, within the default limits.
pub(crate) fn open_default(path: impl AsRef<Path>) -> Result<Arc<DynamicImage>, DecodeError> {
    Raster::open(path).map(Raster::into_shared)
}

/// A PNG of `width × height` whose header is all there is: no pixel data
/// past a token first chunk.
/// Decoding it fails, so a refusal that names the size proves the size was
/// checked first.
#[cfg(test)]
pub(crate) fn header_only_png(width: u32, height: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc = !0u32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
            }
        }
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // 8-bit RGBA, deflate, adaptive filtering, no interlacing.
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    // One row's worth at most: a decoder must reach this chunk to read the
    // header, and finds it far too short for the picture.
    // A zlib stream of one stored block of five zero bytes.
    let data = [
        0x78, 0x01, 0x01, 5, 0, 0xFA, 0xFF, 0, 0, 0, 0, 0, 0, 0x05, 0, 0x01,
    ];
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_checked_from_the_header() {
        // Without pixel data, a decode that got as far as the pixels would
        // fail as damaged; these are refused for their size alone.
        let huge = header_only_png(100_000, 100_000);
        assert!(matches!(
            decode_with(&huge, &DecodeLimits::default()),
            Err(DecodeError::TooLarge)
        ));
        let small = header_only_png(64, 64);
        assert!(matches!(
            decode_with(&small, &DecodeLimits::default().max_pixels(64 * 64 - 1)),
            Err(DecodeError::TooLarge)
        ));
        assert!(matches!(
            decode_with(&small, &DecodeLimits::default()),
            Err(DecodeError::Malformed(_))
        ));
    }
}
