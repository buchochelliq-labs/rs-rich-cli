//! [`Raster`]: a decoded picture, the pixel type every image renderable,
//! [`graphics`](crate::graphics) function and [`Picture`](crate::picture::Picture)
//! takes and gives.
//!
//! rs-rich-art decodes and resamples with the `image` crate, privately: no
//! `image` type is in the default API, so an `image` release that breaks
//! its API is not a major of this crate. The `image-interop` feature adds
//! conversions to and from `image` 0.25's `DynamicImage` and `RgbaImage`,
//! for a program that already holds one.

use std::borrow::Cow;
use std::sync::Arc;

use image::{DynamicImage, RgbaImage};

use crate::decode::{DecodeError, DecodeLimits};

/// A decoded picture, read as 8-bit RGBA: a width, a height and four bytes
/// a pixel, row by row. Cheap to clone (the pixels are shared).
///
/// Build one by decoding ([`Raster::decode`], [`Raster::open`], or
/// [`decode::decode_with`](crate::decode::decode_with) with caller-set
/// [`DecodeLimits`]), from RGBA bytes ([`Raster::from_rgba`]), or, with the
/// `image-interop` feature, from `image`'s types.
///
/// A decoded picture keeps the precision it was decoded with until a
/// renderer samples it, so a 16-bit or grayscale source renders exactly as
/// it would from the decoder's own buffer.
///
/// ```
/// use rich_art::Raster;
///
/// let red = Raster::from_rgba(2, 1, vec![255, 0, 0, 255, 255, 0, 0, 255]).unwrap();
/// assert_eq!(red.dimensions(), (2, 1));
/// assert_eq!(red.pixel(1, 0), Some([255, 0, 0, 255]));
/// assert_eq!(red.pixel(2, 0), None);
/// // The wrong number of bytes for the size is refused, too few or too many.
/// assert!(Raster::from_rgba(2, 2, vec![0; 4]).is_none());
/// assert!(Raster::from_rgba(1, 1, vec![0; 8]).is_none());
/// ```
#[derive(Clone)]
pub struct Raster {
    image: Arc<DynamicImage>,
}

impl Raster {
    /// A raster from `width × height` RGBA pixels, row by row, or `None`
    /// when `rgba` is not exactly `width × height × 4` bytes.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Raster> {
        let len = u64::from(width)
            .checked_mul(u64::from(height))?
            .checked_mul(4)?;
        if u64::try_from(rgba.len()).ok()? != len {
            return None;
        }
        RgbaImage::from_raw(width, height, rgba).map(Raster::from_rgba8)
    }

    /// A `width × height` raster whose pixel at `(x, y)` is `pixel(x, y)`,
    /// `[r, g, b, a]`, asked row by row.
    ///
    /// ```
    /// use rich_art::Raster;
    ///
    /// let ramp = Raster::from_fn(4, 1, |x, _| [x as u8 * 60, 0, 0, 255]);
    /// assert_eq!(ramp.pixel(3, 0), Some([180, 0, 0, 255]));
    /// ```
    pub fn from_fn(width: u32, height: u32, mut pixel: impl FnMut(u32, u32) -> [u8; 4]) -> Raster {
        Raster::from_rgba8(RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba(pixel(x, y))
        }))
    }

    /// A raster of one colour, `[r, g, b, a]`.
    ///
    /// ```
    /// use rich_art::Raster;
    ///
    /// let clear = Raster::filled(3, 2, [0, 0, 0, 0]);
    /// assert_eq!(clear.rgba().len(), 3 * 2 * 4);
    /// ```
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Raster {
        Raster::from_rgba8(RgbaImage::from_pixel(width, height, image::Rgba(rgba)))
    }

    /// Decode a still picture from bytes (PNG, JPEG, GIF, WebP, and AVIF
    /// with the `avif` feature; an animation's first frame), within the
    /// default [`DecodeLimits`].
    ///
    /// ```
    /// use rich_art::Raster;
    /// use rich_art::decode::DecodeError;
    ///
    /// assert!(matches!(Raster::decode(b"not an image"), Err(DecodeError::Format(_))));
    /// ```
    pub fn decode(bytes: &[u8]) -> Result<Raster, DecodeError> {
        crate::decode::decode_with(bytes, &DecodeLimits::default())
    }

    /// Decode a still picture from a file, within the default
    /// [`DecodeLimits`].
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Raster, DecodeError> {
        crate::decode::open_with(path, &DecodeLimits::default())
    }

    /// The width in pixels.
    pub fn width(&self) -> u32 {
        self.image.width()
    }

    /// The height in pixels.
    pub fn height(&self) -> u32 {
        self.image.height()
    }

    /// `(width, height)` in pixels.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width(), self.height())
    }

    /// The RGBA value at `(x, y)`, or `None` outside the raster.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        use image::GenericImageView;
        (x < self.width() && y < self.height()).then(|| self.image.get_pixel(x, y).0)
    }

    /// The pixels as RGBA bytes, row by row: borrowed when the raster is
    /// held as 8-bit RGBA, converted otherwise.
    pub fn rgba(&self) -> Cow<'_, [u8]> {
        match &*self.image {
            DynamicImage::ImageRgba8(rgba) => Cow::Borrowed(rgba.as_raw()),
            other => Cow::Owned(other.to_rgba8().into_raw()),
        }
    }

    /// The pixels as RGBA bytes, row by row, without a copy when this is
    /// the only handle to an 8-bit RGBA raster.
    pub fn into_rgba(self) -> Vec<u8> {
        self.into_rgba8().into_raw()
    }

    // Crate-internal views: the renderers work on `image`'s types.

    pub(crate) fn from_dynamic(image: DynamicImage) -> Raster {
        Raster {
            image: Arc::new(image),
        }
    }

    pub(crate) fn from_rgba8(image: RgbaImage) -> Raster {
        Raster::from_dynamic(DynamicImage::ImageRgba8(image))
    }

    pub(crate) fn dynamic(&self) -> &DynamicImage {
        &self.image
    }

    #[cfg_attr(not(feature = "picture"), allow(dead_code))]
    pub(crate) fn shared(&self) -> &Arc<DynamicImage> {
        &self.image
    }

    pub(crate) fn into_shared(self) -> Arc<DynamicImage> {
        self.image
    }

    /// As 8-bit RGBA: borrowed when held that way.
    pub(crate) fn rgba8(&self) -> Cow<'_, RgbaImage> {
        match &*self.image {
            DynamicImage::ImageRgba8(rgba) => Cow::Borrowed(rgba),
            other => Cow::Owned(other.to_rgba8()),
        }
    }

    pub(crate) fn into_rgba8(self) -> RgbaImage {
        match Arc::try_unwrap(self.image) {
            Ok(DynamicImage::ImageRgba8(rgba)) => rgba,
            Ok(other) => other.to_rgba8(),
            Err(shared) => shared.to_rgba8(),
        }
    }

    #[cfg(test)]
    pub(crate) fn to_rgba8(&self) -> RgbaImage {
        self.rgba8().into_owned()
    }

    /// The pixels as 8-bit RGBA to change in place (copied first when
    /// shared or held another way).
    pub(crate) fn rgba8_mut(&mut self) -> &mut RgbaImage {
        let image = Arc::make_mut(&mut self.image);
        if !matches!(image, DynamicImage::ImageRgba8(_)) {
            *image = DynamicImage::ImageRgba8(image.to_rgba8());
        }
        match image {
            DynamicImage::ImageRgba8(rgba) => rgba,
            _ => unreachable!("converted above"),
        }
    }
}

/// Its size, not its pixels.
impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Raster")
            .field("width", &self.width())
            .field("height", &self.height())
            .finish_non_exhaustive()
    }
}

/// Equal when the size and the RGBA pixels are.
impl PartialEq for Raster {
    fn eq(&self, other: &Raster) -> bool {
        Arc::ptr_eq(&self.image, &other.image)
            || (self.dimensions() == other.dimensions() && self.rgba() == other.rgba())
    }
}

impl Eq for Raster {}

/// Conversions to and from `image` 0.25's types, for a program that
/// already uses `image`. These follow `image` 0.25: a later `image` major
/// gets a feature of its own beside this one.
#[cfg(feature = "image-interop")]
mod interop {
    use super::*;

    impl From<DynamicImage> for Raster {
        /// Keeps the image as it is (no conversion until a renderer samples it).
        fn from(image: DynamicImage) -> Raster {
            Raster::from_dynamic(image)
        }
    }

    impl From<Arc<DynamicImage>> for Raster {
        /// Shares the image: no copy.
        fn from(image: Arc<DynamicImage>) -> Raster {
            Raster { image }
        }
    }

    impl From<RgbaImage> for Raster {
        fn from(image: RgbaImage) -> Raster {
            Raster::from_rgba8(image)
        }
    }

    impl From<Raster> for DynamicImage {
        fn from(raster: Raster) -> DynamicImage {
            Arc::try_unwrap(raster.image).unwrap_or_else(|shared| (*shared).clone())
        }
    }

    impl From<Raster> for RgbaImage {
        fn from(raster: Raster) -> RgbaImage {
            raster.into_rgba8()
        }
    }

    impl Raster {
        /// The image as `image` 0.25 holds it.
        ///
        /// ```
        /// use rich_art::Raster;
        ///
        /// let raster = Raster::from(image::RgbaImage::new(4, 2));
        /// assert_eq!(raster.as_dynamic_image().width(), 4);
        /// let back: image::RgbaImage = raster.into();
        /// assert_eq!(back.dimensions(), (4, 2));
        /// ```
        pub fn as_dynamic_image(&self) -> &DynamicImage {
            &self.image
        }

        /// The pixels as `image` 0.25's 8-bit RGBA buffer.
        pub fn to_rgba_image(&self) -> RgbaImage {
            self.rgba8().into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Raster;

    #[test]
    fn rgba_bytes_must_match_the_size_exactly() {
        assert!(Raster::from_rgba(2, 2, vec![0; 16]).is_some());
        assert!(Raster::from_rgba(2, 2, vec![0; 17]).is_none());
        assert!(Raster::from_rgba(2, 2, vec![0; 20]).is_none());
        assert!(Raster::from_rgba(2, 2, vec![0; 15]).is_none());
        assert!(Raster::from_rgba(u32::MAX, u32::MAX, vec![0; 16]).is_none());
        assert!(Raster::from_rgba(u32::MAX, 2, Vec::new()).is_none());
        // What is accepted encodes.
        let raster = Raster::from_rgba(2, 1, vec![1; 8]).unwrap();
        assert!(crate::graphics::encode_png(&raster).is_some());
    }
}
