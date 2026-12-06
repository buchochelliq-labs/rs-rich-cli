//! The asset model (#566, #579, #585): what a micro asset is, independent of
//! where it was loaded from or how a terminal will draw it.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use rich::cells::cell_len;

use crate::error::MicroError;
use crate::name::check_name;

/// The widest asset, in cells. Micro assets are emoji-sized; anything wider
/// is an image, not an inline icon.
pub const MAX_COLS: u16 = 4;
/// The tallest asset, in rows (#711). A one-row asset sits in a line of
/// text; a two-row one (a 2×2 icon, a 3×2 animation) reserves the row below
/// the line it sits on. Anything taller is an image, not an inline icon.
pub const MAX_ROWS: u16 = 2;
/// The longest alt text, in characters.
pub const MAX_ALT_CHARS: usize = 200;

/// Whether an asset is a still image or moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AssetKind {
    /// A still image.
    #[default]
    Static,
    /// An animation.
    Animated,
}

impl AssetKind {
    /// Its name in a manifest: `static` or `animated`.
    pub fn as_str(self) -> &'static str {
        match self {
            AssetKind::Static => "static",
            AssetKind::Animated => "animated",
        }
    }
}

impl FromStr for AssetKind {
    type Err = MicroError;
    fn from_str(value: &str) -> Result<Self, MicroError> {
        match value {
            "static" => Ok(AssetKind::Static),
            "animated" => Ok(AssetKind::Animated),
            other => Err(MicroError::manifest(
                "",
                crate::error::ManifestProblem::UnknownValue {
                    key: "kind".to_string(),
                    value: other.to_string(),
                },
            )),
        }
    }
}

/// An asset's footprint in terminal cells: columns × rows. The default is
/// 2×1, the footprint of an emoji (a cell is about twice as tall as it is
/// wide). Any size from 1×1 to [`MAX_COLS`] × [`MAX_ROWS`] (4×2) is allowed:
/// 1 to 4 columns, 1 or 2 rows. A two-row asset (a 2×2 icon, a 3×2
/// animation) reserves the row below the line it sits on; see
/// [`MicroRows`](crate::MicroRows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellSize {
    cols: u16,
    rows: u16,
}

impl Default for CellSize {
    fn default() -> Self {
        CellSize { cols: 2, rows: 1 }
    }
}

impl CellSize {
    /// `cols` × `rows`, checked: 1..=[`MAX_COLS`] columns and
    /// 1..=[`MAX_ROWS`] rows.
    pub fn new(cols: u16, rows: u16) -> Result<Self, MicroError> {
        if cols == 0 || rows == 0 {
            return Err(MicroError::InvalidSize(format!(
                "micro asset size {cols}x{rows}: columns and rows must be at least 1"
            )));
        }
        if cols > MAX_COLS || rows > MAX_ROWS {
            return Err(MicroError::InvalidSize(format!(
                "micro asset size {cols}x{rows}: at most {MAX_COLS} columns and {MAX_ROWS} \
                 rows ({MAX_COLS}x{MAX_ROWS}); anything larger is an image, not a micro asset"
            )));
        }
        Ok(CellSize { cols, rows })
    }

    /// The width in cells.
    pub fn cols(self) -> usize {
        self.cols as usize
    }

    /// The height in rows.
    pub fn rows(self) -> usize {
        self.rows as usize
    }

    /// Whether it takes more than one row: such an asset reserves the rows
    /// below the line it sits on.
    pub fn is_multi_row(self) -> bool {
        self.rows > 1
    }
}

impl fmt::Display for CellSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.cols, self.rows)
    }
}

impl FromStr for CellSize {
    type Err = MicroError;
    /// `"2x1"`, `"1x1"`, `"2x2"`, `"3x2"`.
    fn from_str(value: &str) -> Result<Self, MicroError> {
        let bad = || {
            MicroError::InvalidSize(format!(
                "micro asset size {value:?}: write columns x rows, like \"2x1\""
            ))
        };
        let (cols, rows) = value.split_once(['x', 'X']).ok_or_else(bad)?;
        let parse = |part: &str| {
            if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
                Err(bad())
            } else {
                part.parse::<u16>().map_err(|_| bad())
            }
        };
        CellSize::new(parse(cols)?, parse(rows)?)
    }
}

/// An image file format a package may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageFormat {
    /// PNG.
    Png,
    /// Animated PNG: a PNG with an `acTL` chunk.
    Apng,
    /// GIF.
    Gif,
    /// WebP.
    WebP,
}

impl ImageFormat {
    /// Its name in a manifest: `png`, `apng`, `gif` or `webp`.
    pub fn as_str(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Apng => "apng",
            ImageFormat::Gif => "gif",
            ImageFormat::WebP => "webp",
        }
    }
}

/// What an image's header says, read without decoding it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ImageInfo {
    /// The file format.
    pub format: ImageFormat,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// 1 for a still image.
    pub frames: u32,
}

impl ImageInfo {
    /// The bytes it takes decoded, as RGBA, every frame at canvas size.
    pub fn decoded_bytes(&self) -> u64 {
        self.width as u64 * self.height as u64 * 4 * self.frames.max(1) as u64
    }
}

/// One image in a package: its path inside the package, its header and its
/// size on disk. The bytes are read on demand
/// ([`MicroAsset::read_variant`]), never kept.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ImageRef {
    /// Its path inside the package.
    pub path: String,
    /// What its header says.
    pub info: ImageInfo,
    /// Its size on disk, in bytes.
    pub bytes: u64,
}

/// The images an asset can be drawn from. An asset built in code may have
/// none and render only its fallback.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Variants {
    /// The still image; also the static frame of an animation.
    pub static_image: Option<ImageRef>,
    /// A GIF, APNG or WebP animation.
    pub animation: Option<ImageRef>,
    /// An animation as a sequence of still images.
    pub frames: Vec<ImageRef>,
}

impl Variants {
    /// Whether there is no image at all.
    pub fn is_empty(&self) -> bool {
        self.static_image.is_none() && self.animation.is_none() && self.frames.is_empty()
    }

    /// Every image, static first.
    pub fn iter(&self) -> impl Iterator<Item = &ImageRef> {
        self.static_image
            .iter()
            .chain(self.animation.iter())
            .chain(self.frames.iter())
    }
}

/// What to show where no image can be drawn: an emoji, a short text, or both.
/// Each must fit the asset's columns and hold no whitespace or control
/// characters. With neither, the alt text is used, cut to fit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Fallback {
    /// An emoji to show instead.
    pub emoji: Option<String>,
    /// A short text to show instead.
    pub text: Option<String>,
}

/// A registry layer, in ascending precedence: a later layer wins. The
/// order (`Ord`) is the precedence, and is promised; a layer may be added
/// in a minor release (a system-wide one), so a `match` needs a `_` arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Layer {
    /// Shipped with the library.
    BuiltIn,
    /// The user's own assets (`~/.config/rich/micro/`, or
    /// `$XDG_CONFIG_HOME/rich/micro/`).
    User,
    /// A trusted project's assets (`.rich/micro/`).
    Project,
    /// Added in code.
    Inline,
}

impl Layer {
    /// Every layer, lowest precedence first.
    pub const ALL: &'static [Layer] = &[Layer::BuiltIn, Layer::User, Layer::Project, Layer::Inline];

    /// Its name: `built-in`, `user`, `project` or `inline`.
    pub fn as_str(self) -> &'static str {
        match self {
            Layer::BuiltIn => "built-in",
            Layer::User => "user",
            Layer::Project => "project",
            Layer::Inline => "inline",
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a package's files live, so its images can be read later.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PackageLocation {
    /// A package directory.
    Directory(PathBuf),
    /// A zip archive, and the package's folder inside it (`""` at its root).
    Archive {
        /// The archive's path.
        path: PathBuf,
        /// The package's folder inside it, `""` at its root.
        prefix: String,
    },
    /// The library's own built-in set, compiled in: the package's folder in
    /// it (`status/success`).
    BuiltIn(String),
}

/// Where an asset came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Origin {
    /// The layer it was loaded into.
    pub layer: Layer,
    /// The pack it was installed with, if any.
    pub pack: Option<String>,
    /// Its package, when it was loaded from one.
    pub location: Option<PackageLocation>,
}

impl Default for Origin {
    fn default() -> Self {
        Origin {
            layer: Layer::Inline,
            pack: None,
            location: None,
        }
    }
}

impl fmt::Display for Origin {
    /// The layer, the pack and the package's path, with any control or
    /// format character in the pack's name or the path made visible.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::text::shown(&OriginText(self).to_string()))
    }
}

/// [`Origin`]'s text before its controls are made visible.
struct OriginText<'a>(&'a Origin);

impl fmt::Display for OriginText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let origin = self.0;
        f.write_str(origin.layer.as_str())?;
        if let Some(pack) = &origin.pack {
            write!(f, " pack {pack}")?;
        }
        match &origin.location {
            Some(PackageLocation::Directory(path)) => write!(f, " ({})", path.display()),
            Some(PackageLocation::Archive { path, prefix }) if prefix.is_empty() => {
                write!(f, " ({})", path.display())
            }
            Some(PackageLocation::Archive { path, prefix }) => {
                write!(f, " ({}!{prefix})", path.display())
            }
            Some(PackageLocation::BuiltIn(prefix)) => write!(f, " (builtin:{prefix})"),
            None => Ok(()),
        }
    }
}

/// An emoji-sized inline image or animation.
///
/// ```
/// use rich_micro::{CellSize, MicroAsset};
///
/// let asset = MicroAsset::new("status/ok", "green check mark")?
///     .with_emoji("✅")?
///     .with_text("OK")?;
/// assert_eq!(asset.size(), CellSize::default()); // 2x1
/// assert!(MicroAsset::new("status/ok", "check")?.with_size(CellSize::new(1, 1)?)?.with_emoji("✅").is_err());
/// # Ok::<(), rich_micro::MicroError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MicroAsset {
    name: String,
    kind: AssetKind,
    size: CellSize,
    variants: Variants,
    alt: String,
    fallback: Fallback,
    aliases: Vec<String>,
    origin: Origin,
    version: Option<String>,
    license: Option<String>,
    author: Option<String>,
    ignored_keys: Vec<String>,
}

impl MicroAsset {
    /// A static 2×1 asset with no images, in the inline layer. `alt` is
    /// mandatory: it is what screen readers, logs and plain exports show.
    pub fn new(name: &str, alt: &str) -> Result<Self, MicroError> {
        check_name(name)?;
        check_alt(alt)?;
        Ok(MicroAsset {
            name: name.to_string(),
            kind: AssetKind::Static,
            size: CellSize::default(),
            variants: Variants::default(),
            alt: alt.trim().to_string(),
            fallback: Fallback::default(),
            aliases: Vec::new(),
            origin: Origin::default(),
            version: None,
            license: None,
            author: None,
            ignored_keys: Vec::new(),
        })
    }

    /// Change the size; the fallbacks set so far must still fit.
    pub fn with_size(mut self, size: CellSize) -> Result<Self, MicroError> {
        for value in [&self.fallback.emoji, &self.fallback.text]
            .into_iter()
            .flatten()
        {
            check_fallback(value, size)?;
        }
        self.size = size;
        Ok(self)
    }

    /// An emoji to show where no image can be drawn.
    pub fn with_emoji(mut self, emoji: &str) -> Result<Self, MicroError> {
        check_fallback(emoji, self.size)?;
        self.fallback.emoji = Some(emoji.to_string());
        Ok(self)
    }

    /// A short text to show where neither an image nor emoji can be.
    pub fn with_text(mut self, text: &str) -> Result<Self, MicroError> {
        check_fallback(text, self.size)?;
        self.fallback.text = Some(text.to_string());
        Ok(self)
    }

    /// Set whether it is still or animated.
    #[must_use]
    pub fn with_kind(mut self, kind: AssetKind) -> Self {
        self.kind = kind;
        self
    }

    /// Set the images it can be drawn from: only the package reader does,
    /// so an asset's images always come from a package.
    #[must_use]
    pub(crate) fn with_variants(mut self, variants: Variants) -> Self {
        self.variants = variants;
        self
    }

    /// Another name for this asset, resolved within its layer.
    pub fn with_alias(mut self, alias: &str) -> Result<Self, MicroError> {
        check_name(alias)?;
        if alias != self.name && !self.aliases.iter().any(|a| a == alias) {
            self.aliases.push(alias.to_string());
        }
        Ok(self)
    }

    /// Set where it came from: the reader (its package) and the registry
    /// (its layer) do.
    #[must_use]
    pub(crate) fn with_origin(mut self, origin: Origin) -> Self {
        self.origin = origin;
        self
    }

    /// Set its version: plain text, as a package's must be (no control or
    /// format characters).
    pub fn with_version(mut self, version: &str) -> Result<Self, MicroError> {
        self.version = Some(check_plain("version", version)?);
        Ok(self)
    }

    /// Set its licence: plain text, as a package's must be.
    pub fn with_license(mut self, license: &str) -> Result<Self, MicroError> {
        self.license = Some(check_plain("license", license)?);
        Ok(self)
    }

    /// Set its author: plain text, as a package's must be.
    pub fn with_author(mut self, author: &str) -> Result<Self, MicroError> {
        self.author = Some(check_plain("author", author)?);
        Ok(self)
    }

    /// Check what the builder methods cannot check one at a time: an animated
    /// asset needs an animation or frames.
    pub fn validate(&self) -> Result<(), MicroError> {
        if self.kind == AssetKind::Animated
            && self.variants.animation.is_none()
            && self.variants.frames.is_empty()
        {
            return Err(MicroError::manifest(
                "",
                crate::error::ManifestProblem::AnimatedWithoutImages(self.name.clone()),
            ));
        }
        Ok(())
    }

    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is still or animated.
    pub fn kind(&self) -> AssetKind {
        self.kind
    }

    /// Its size in cells.
    pub fn size(&self) -> CellSize {
        self.size
    }

    /// Its width in cells: what it always measures, however it is drawn.
    pub fn cols(&self) -> usize {
        self.size.cols()
    }

    /// Its height in rows: 1, or 2 for an asset that reserves the row below
    /// its line.
    pub fn rows(&self) -> usize {
        self.size.rows()
    }

    /// The images it can be drawn from.
    pub fn variants(&self) -> &Variants {
        &self.variants
    }

    /// Its alt text.
    pub fn alt(&self) -> &str {
        &self.alt
    }

    /// What to show where no image can be drawn.
    pub fn fallback(&self) -> &Fallback {
        &self.fallback
    }

    /// Its emoji fallback, if any (as [`fallback`](Self::fallback) holds).
    pub fn emoji(&self) -> Option<&str> {
        self.fallback.emoji.as_deref()
    }

    /// Its text fallback, if any (as [`fallback`](Self::fallback) holds).
    pub fn text(&self) -> Option<&str> {
        self.fallback.text.as_deref()
    }

    /// Its other names.
    pub fn aliases(&self) -> &[String] {
        &self.aliases
    }

    /// Where it came from.
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Its version, if its package states one.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// Its licence, if its package states one.
    pub fn license(&self) -> Option<&str> {
        self.license.as_deref()
    }

    /// Its author, if its package states one.
    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    /// Keys of its package's manifest this release does not know, and
    /// ignored: a newer writer's optional keys, or a typo. A key inside
    /// `fallback` is written `fallback.KEY`. Empty for an asset built in
    /// code.
    pub fn ignored_keys(&self) -> &[String] {
        &self.ignored_keys
    }

    pub(crate) fn with_ignored_keys(mut self, keys: Vec<String>) -> Self {
        self.ignored_keys = keys;
        self
    }

    /// Read one of this asset's images from its package, under `limits`,
    /// and check it again as loading did: its header must be the format it
    /// was, a still image must still be still (an animation must still
    /// move), and its size, frames and decoded bytes must be within
    /// `limits`. Errors when the asset has no package, or the file changed
    /// and no longer passes.
    pub fn read_variant(
        &self,
        image: &ImageRef,
        limits: &crate::PackageLimits,
    ) -> Result<Vec<u8>, MicroError> {
        let location = self.origin.location.as_ref().ok_or_else(|| {
            MicroError::io(
                format!("micro asset {:?}", self.name),
                std::io::Error::new(std::io::ErrorKind::NotFound, "it has no package"),
            )
        })?;
        let bytes = crate::package::read_file(location, &image.path, limits)?;
        let shown = format!("micro asset {:?}: {}", self.name, image.path);
        let info = crate::image::sniff(&bytes, limits.max_frames)
            .map_err(|e| MicroError::image(&shown, e))?;
        if info.format != image.info.format {
            return Err(MicroError::image(
                &shown,
                crate::error::ImageError::Changed {
                    was: image.info.format,
                    now: info.format,
                },
            ));
        }
        let animation = image.info.frames > 1 || self.variants.animation.as_ref() == Some(image);
        crate::image::check_header(&info, animation, limits, &shown)?;
        Ok(bytes)
    }
}

/// `value` for the free-text field `key`, refused when it holds a control
/// or format character (see the crate's text rules).
pub(crate) fn check_plain(key: &str, value: &str) -> Result<String, MicroError> {
    match crate::text::forbidden(value) {
        Some(character) => Err(MicroError::manifest(
            "",
            crate::error::ManifestProblem::ControlCharacter {
                key: key.to_string(),
                character,
            },
        )),
        None => Ok(value.to_string()),
    }
}

fn check_alt(alt: &str) -> Result<(), MicroError> {
    let trimmed = alt.trim();
    if trimmed.is_empty() {
        return Err(MicroError::InvalidAlt(
            "micro asset alt text is required".to_string(),
        ));
    }
    if let Some(c) = crate::text::forbidden(trimmed) {
        return Err(MicroError::InvalidAlt(format!(
            "micro asset alt text {trimmed:?} holds a control or format character (U+{:04X})",
            c as u32
        )));
    }
    if trimmed.chars().count() > MAX_ALT_CHARS {
        return Err(MicroError::InvalidAlt(format!(
            "micro asset alt text is longer than {MAX_ALT_CHARS} characters"
        )));
    }
    Ok(())
}

/// A fallback must be non-empty, fit `size`, and hold no whitespace (it would
/// let wrapping split the asset) or control characters.
pub(crate) fn check_fallback(value: &str, size: CellSize) -> Result<(), MicroError> {
    if value.is_empty() {
        return Err(MicroError::InvalidFallback(
            "micro asset fallback is empty".to_string(),
        ));
    }
    if crate::text::forbidden(value).is_some()
        || value
            .chars()
            .any(|c| c.is_whitespace() || crate::render::is_sentinel(c))
    {
        return Err(MicroError::InvalidFallback(format!(
            "micro asset fallback {value:?} holds whitespace, control or format characters"
        )));
    }
    let width = cell_len(value);
    if width == 0 || width > size.cols() {
        return Err(MicroError::InvalidFallback(format!(
            "micro asset fallback {value:?} is {width} cells wide; it must fit {} columns",
            size.cols()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!("2x1".parse::<CellSize>().unwrap(), CellSize::default());
        assert_eq!("1x1".parse::<CellSize>().unwrap().cols(), 1);
        // Two rows (#711): every width up to four columns.
        for cols in 1..=MAX_COLS {
            let size: CellSize = format!("{cols}x2").parse().unwrap();
            assert_eq!((size.cols(), size.rows()), (cols as usize, 2));
            assert!(size.is_multi_row());
        }
        assert!(!CellSize::default().is_multi_row());
        assert_eq!("3X2".parse::<CellSize>().unwrap().to_string(), "3x2");
        for refused in ["2x3", "1x3", "5x2", "4x9"] {
            let err = refused.parse::<CellSize>().unwrap_err().to_string();
            assert!(err.contains("at most 4 columns and 2 rows (4x2)"), "{err}");
        }
        assert!(matches!(
            CellSize::new(2, 3),
            Err(MicroError::InvalidSize(_))
        ));
        assert!("0x1".parse::<CellSize>().is_err());
        assert!("2x0".parse::<CellSize>().is_err());
        assert!("5x1".parse::<CellSize>().is_err());
        assert!("x1".parse::<CellSize>().is_err());
        assert!("+2x1".parse::<CellSize>().is_err());
        assert!("99999x1".parse::<CellSize>().is_err());
    }

    #[test]
    fn alt_is_mandatory() {
        assert!(matches!(
            MicroAsset::new("a", "  "),
            Err(MicroError::InvalidAlt(_))
        ));
        assert!(MicroAsset::new("a", "bell\u{7}").is_err());
        assert!(MicroAsset::new("A", "x").is_err());
    }

    #[test]
    fn fallbacks_must_fit() {
        let one = CellSize::new(1, 1).unwrap();
        let asset = MicroAsset::new("a", "alt").unwrap();
        assert!(asset.clone().with_emoji("🚀").is_ok());
        assert!(asset.clone().with_text("OK").is_ok());
        assert!(asset.clone().with_text("OKAY").is_err());
        assert!(asset.clone().with_text("o k").is_err());
        assert!(asset.clone().with_text("").is_err());
        assert!(asset.clone().with_text("\u{1b}[31m").is_err());
        let rocket = asset.clone().with_emoji("🚀").unwrap();
        assert!(rocket.with_size(one).is_err());
        assert!(asset.with_size(one).unwrap().with_text("*").is_ok());
    }

    #[test]
    fn animated_needs_motion() {
        let asset = MicroAsset::new("a", "alt")
            .unwrap()
            .with_kind(AssetKind::Animated);
        assert!(asset.validate().is_err());
    }
}
