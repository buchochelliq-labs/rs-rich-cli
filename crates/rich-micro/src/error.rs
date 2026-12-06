//! Errors (#955 item 19): one enum, [`MicroError`], with typed payloads.
//!
//! Every enum here is `#[non_exhaustive]`, so a later release can add a
//! reason without a breaking change. Where a failure has a cause (an I/O
//! error, rs-rich-art's decoder, a value the asset's own rules refuse), it
//! is the error's [`source`](std::error::Error::source), shared (`Arc`) so
//! the error stays `Clone`; the errors are not `PartialEq`.
//!
//! Paths and values quoted in a payload are kept as found (file names and
//! package text are untrusted); `Display` shows them with every control and
//! format character made visible. The messages' wording is not part of the
//! SemVer promise; the variants and their fields are.

use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::model::ImageFormat;

/// Why an asset, a package or a lookup was rejected.
///
/// ```
/// use rich_micro::{LimitKind, MicroAsset, MicroError};
///
/// let error = MicroAsset::new("Rocket", "a rocket").unwrap_err();
/// assert!(matches!(error, MicroError::InvalidName(ref name) if name == "Rocket"));
/// # let _ = LimitKind::Frames;
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum MicroError {
    /// A name outside `[a-z0-9_-]` segments joined by `/`: the name.
    InvalidName(String),
    /// A cell size that is not allowed (zero, more than 4 columns, more
    /// than 2 rows, or not `COLSxROWS`): what is wrong with it.
    InvalidSize(String),
    /// Alt text is mandatory, printable, and at most
    /// [`MAX_ALT_CHARS`](crate::MAX_ALT_CHARS) characters: what is wrong
    /// with it.
    InvalidAlt(String),
    /// A fallback that does not fit the asset's cells, or holds whitespace,
    /// control or format characters: what is wrong with it.
    InvalidFallback(String),
    /// A malformed or unsupported manifest, pack index or archive.
    #[non_exhaustive]
    Manifest {
        /// The file, as messages name it (`ARCHIVE!ENTRY` inside an
        /// archive); empty for an asset built in code.
        path: String,
        /// What is wrong with it.
        problem: ManifestProblem,
    },
    /// A manifest or pack index whose `schema_version` this release does
    /// not read: written for a newer reader (or an older one this release
    /// no longer reads).
    #[non_exhaustive]
    UnsupportedSchema {
        /// The file, as messages name it.
        path: String,
        /// The `schema_version` it states.
        found: u64,
        /// The schema versions this release reads
        /// ([`SCHEMA_VERSIONS`](crate::package::SCHEMA_VERSIONS)).
        supported: RangeInclusive<u64>,
    },
    /// A value of a known key that this release does not know (a `kind`,
    /// or a `size` beyond 4×2): the package needs a newer reader. Only that
    /// package is refused; a pack still loads its others.
    #[non_exhaustive]
    NeedsNewerReader {
        /// The manifest, as messages name it.
        path: String,
        /// The key (`kind`, `size`).
        key: String,
        /// Its value, as written (a size as `COLSxROWS`).
        value: String,
    },
    /// A package, a file in it, or an authoring source that breaks a hard
    /// limit.
    #[non_exhaustive]
    Limit {
        /// The file, as messages name it.
        path: String,
        /// Which limit.
        limit: LimitKind,
        /// What was found, when it is known (a read that ran past the limit
        /// stops there, so its size is not). For
        /// [`LimitKind::Dimension`], the longer side.
        value: Option<u64>,
        /// The limit.
        max: u64,
    },
    /// A path that escapes the package: absolute, `..`, or a link out of it.
    #[non_exhaustive]
    UnsafePath {
        /// The path, as written or as messages name it.
        path: String,
        /// Why it is refused.
        reason: UnsafePathReason,
    },
    /// An image whose header could not be read, whose format is not
    /// allowed, or that would not decode or encode.
    #[non_exhaustive]
    Image {
        /// The file, as messages name it; empty for an image passed in
        /// memory.
        path: String,
        /// What is wrong with it: also the
        /// [`source`](std::error::Error::source).
        source: ImageError,
    },
    /// No asset of this name in any layer: the name.
    UnknownAsset(String),
    /// An I/O or archive error, with the path it happened on.
    #[non_exhaustive]
    Io {
        /// The file, as messages name it.
        path: String,
        /// What failed: also the [`source`](std::error::Error::source).
        source: Arc<std::io::Error>,
    },
}

impl MicroError {
    /// An [`Io`](MicroError::Io) error.
    pub(crate) fn io(path: impl fmt::Display, source: std::io::Error) -> Self {
        MicroError::Io {
            path: path.to_string(),
            source: Arc::new(source),
        }
    }

    /// An [`Io`](MicroError::Io) error from a message.
    pub(crate) fn io_other(path: impl fmt::Display, message: &str) -> Self {
        MicroError::io(path, std::io::Error::other(message.to_string()))
    }

    /// A [`Manifest`](MicroError::Manifest) error.
    pub(crate) fn manifest(path: impl fmt::Display, problem: ManifestProblem) -> Self {
        MicroError::Manifest {
            path: path.to_string(),
            problem,
        }
    }

    /// A [`Limit`](MicroError::Limit) error.
    pub(crate) fn limit(
        path: impl fmt::Display,
        limit: LimitKind,
        value: Option<u64>,
        max: u64,
    ) -> Self {
        MicroError::Limit {
            path: path.to_string(),
            limit,
            value,
            max,
        }
    }

    /// An [`Image`](MicroError::Image) error.
    pub(crate) fn image(path: impl fmt::Display, source: ImageError) -> Self {
        MicroError::Image {
            path: path.to_string(),
            source,
        }
    }

    /// An [`UnsafePath`](MicroError::UnsafePath) error.
    pub(crate) fn unsafe_path(path: impl fmt::Display, reason: UnsafePathReason) -> Self {
        MicroError::UnsafePath {
            path: path.to_string(),
            reason,
        }
    }
}

/// What is wrong with a manifest, a pack index or an archive.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ManifestProblem {
    /// Not JSON: the parser's message.
    InvalidJson(String),
    /// JSON, but not an object.
    NotAnObject,
    /// No `schema_version`.
    MissingSchemaVersion,
    /// A `schema_version` that is not a whole number.
    SchemaVersionNotANumber,
    /// A required key is missing: the key.
    MissingKey(String),
    /// A key holds the wrong type of value.
    #[non_exhaustive]
    WrongType {
        /// The key (`size.cols` inside `size`).
        key: String,
        /// What it must be (`a string`, `a list of strings`).
        expected: &'static str,
    },
    /// A free-text key holds a control or format character.
    #[non_exhaustive]
    ControlCharacter {
        /// The key.
        key: String,
        /// The first such character.
        character: char,
    },
    /// A value the asset's own rules refuse (its alt text, size, a
    /// fallback, an alias): that error, also the
    /// [`source`](std::error::Error::source).
    Value(Box<MicroError>),
    /// A value a key does not take, outside a package (`"vector"` parsed
    /// as an [`AssetKind`](crate::AssetKind)).
    #[non_exhaustive]
    UnknownValue {
        /// The key.
        key: String,
        /// The value, as written.
        value: String,
    },
    /// An animated asset with neither an animation nor frames: its name.
    AnimatedWithoutImages(String),
    /// An encrypted archive entry: its name.
    EncryptedEntry(String),
    /// An archive entry that appears twice: its name.
    DuplicateEntry(String),
    /// Neither `manifest.json` nor `pack.json` at the root.
    NoManifest,
    /// A pack where a package was expected.
    NotAPackage,
    /// A package where a pack was expected.
    NotAPack,
    /// A package a pack lists that is not there.
    MissingPackage,
}

impl fmt::Display for ManifestProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestProblem::InvalidJson(message) => write!(f, "invalid JSON: {message}"),
            ManifestProblem::NotAnObject => f.write_str("not a JSON object"),
            ManifestProblem::MissingSchemaVersion => f.write_str("missing schema_version"),
            ManifestProblem::SchemaVersionNotANumber => {
                f.write_str("unsupported schema_version: it is a whole number")
            }
            ManifestProblem::MissingKey(key) => write!(f, "missing {key:?}"),
            ManifestProblem::WrongType { key, expected } => {
                write!(f, "{key:?} must be {expected}")
            }
            ManifestProblem::ControlCharacter { key, character } => write!(
                f,
                "{key:?} holds a control or format character (U+{:04X})",
                *character as u32
            ),
            ManifestProblem::Value(error) => fmt::Display::fmt(&Message(error), f),
            ManifestProblem::UnknownValue { key, value } => {
                write!(f, "unknown {key} {value:?}")
            }
            ManifestProblem::AnimatedWithoutImages(name) => write!(
                f,
                "micro asset {name:?} is animated but has no animation or frames"
            ),
            ManifestProblem::EncryptedEntry(name) => write!(f, "{name:?} is encrypted"),
            ManifestProblem::DuplicateEntry(name) => write!(f, "{name:?} appears twice"),
            ManifestProblem::NoManifest => write!(
                f,
                "no {} or {}",
                crate::package::MANIFEST,
                crate::package::PACK_INDEX
            ),
            ManifestProblem::NotAPackage => f.write_str("a pack, not a package"),
            ManifestProblem::NotAPack => f.write_str("a package, not a pack"),
            ManifestProblem::MissingPackage => f.write_str("no such package"),
        }
    }
}

/// Which hard limit was broken: a field of
/// [`PackageLimits`](crate::PackageLimits), or one of the authoring
/// pipeline's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LimitKind {
    /// [`PackageLimits::max_archive_bytes`](crate::PackageLimits::max_archive_bytes).
    ArchiveBytes,
    /// [`PackageLimits::max_file_bytes`](crate::PackageLimits::max_file_bytes).
    FileBytes,
    /// [`PackageLimits::max_manifest_bytes`](crate::PackageLimits::max_manifest_bytes).
    ManifestBytes,
    /// [`PackageLimits::max_entries`](crate::PackageLimits::max_entries).
    Entries,
    /// [`PackageLimits::max_total_bytes`](crate::PackageLimits::max_total_bytes).
    TotalBytes,
    /// [`PackageLimits::max_dimension`](crate::PackageLimits::max_dimension).
    Dimension,
    /// [`PackageLimits::max_frames`](crate::PackageLimits::max_frames).
    Frames,
    /// [`PackageLimits::max_decoded_bytes`](crate::PackageLimits::max_decoded_bytes).
    DecodedBytes,
    /// [`PackageLimits::max_packages`](crate::PackageLimits::max_packages).
    Packages,
    /// [`PackageLimits::max_layer_packages`](crate::PackageLimits::max_layer_packages).
    LayerPackages,
    /// [`PackageLimits::max_layer_bytes`](crate::PackageLimits::max_layer_bytes).
    LayerBytes,
    /// [`MAX_SOURCE_BYTES`](crate::pipeline::MAX_SOURCE_BYTES): an
    /// authoring source's file size.
    SourceBytes,
    /// [`MAX_SOURCE_DIMENSION`](crate::pipeline::MAX_SOURCE_DIMENSION): an
    /// authoring source's side.
    SourceDimension,
    /// The pipeline's
    /// [`FrameBudget::max_bytes`](rich_art::graphics::FrameBudget::max_bytes):
    /// what the fitted frames take.
    FittedBytes,
}

impl LimitKind {
    /// Its name: the [`PackageLimits`](crate::PackageLimits) field
    /// (`max_file_bytes`), or the pipeline's constant or budget.
    pub fn name(self) -> &'static str {
        match self {
            LimitKind::ArchiveBytes => "max_archive_bytes",
            LimitKind::FileBytes => "max_file_bytes",
            LimitKind::ManifestBytes => "max_manifest_bytes",
            LimitKind::Entries => "max_entries",
            LimitKind::TotalBytes => "max_total_bytes",
            LimitKind::Dimension => "max_dimension",
            LimitKind::Frames => "max_frames",
            LimitKind::DecodedBytes => "max_decoded_bytes",
            LimitKind::Packages => "max_packages",
            LimitKind::LayerPackages => "max_layer_packages",
            LimitKind::LayerBytes => "max_layer_bytes",
            LimitKind::SourceBytes => "MAX_SOURCE_BYTES",
            LimitKind::SourceDimension => "MAX_SOURCE_DIMENSION",
            LimitKind::FittedBytes => "budget.max_bytes",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Why a path was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UnsafePathReason {
    /// The path is empty.
    Empty,
    /// The path is absolute.
    Absolute,
    /// A backslash, colon or NUL.
    ForbiddenCharacter,
    /// A control or format character.
    ControlCharacter,
    /// An empty or `.` segment.
    DotSegment,
    /// A `..` segment.
    ParentSegment,
    /// An archive entry that is a symbolic link.
    SymbolicLink,
    /// A link that leads out of the package or pack.
    LinksOut,
}

impl fmt::Display for UnsafePathReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UnsafePathReason::Empty => "empty",
            UnsafePathReason::Absolute => "absolute",
            UnsafePathReason::ForbiddenCharacter => "backslashes, colons and NULs are not allowed",
            UnsafePathReason::ControlCharacter => "control and format characters are not allowed",
            UnsafePathReason::DotSegment => "empty or `.` segment",
            UnsafePathReason::ParentSegment => "`..` leads out of the package",
            UnsafePathReason::SymbolicLink => "a symbolic link",
            UnsafePathReason::LinksOut => "a link out of the package",
        })
    }
}

/// What is wrong with an image.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ImageError {
    /// Not a PNG, APNG, GIF or WebP image.
    UnknownFormat,
    /// A truncated or malformed header.
    Malformed(ImageFormat),
    /// A zero width or height.
    ZeroDimension(ImageFormat),
    /// No frames.
    NoFrames,
    /// A still image (the static image or a frame) that moves.
    Animated,
    /// An animation that is a still PNG: an animation is a GIF, APNG or
    /// WebP.
    StillAnimation,
    /// The file changed since its package was loaded.
    #[non_exhaustive]
    Changed {
        /// Its format when the package was loaded.
        was: ImageFormat,
        /// Its format now.
        now: ImageFormat,
    },
    /// rs-rich-art's decoder refused it: also the
    /// [`source`](std::error::Error::source).
    Decode(rich_art::decode::DecodeError),
    /// It could not be encoded in this format.
    Encode(ImageFormat),
    /// The pipeline's settings are out of range: which.
    InvalidSettings(String),
}

/// A format's name in messages.
fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Apng => "APNG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::UnknownFormat => f.write_str("not a PNG, APNG, GIF or WebP image"),
            ImageError::Malformed(format) => {
                write!(f, "truncated or malformed {} header", format_name(*format))
            }
            ImageError::ZeroDimension(format) => {
                write!(f, "{} with a zero dimension", format_name(*format))
            }
            ImageError::NoFrames => f.write_str("the image has no frames"),
            ImageError::Animated => {
                f.write_str("it is animated; the static image and frames must be still images")
            }
            ImageError::StillAnimation => {
                f.write_str("it is a still PNG; an animation is a GIF, APNG or WebP")
            }
            ImageError::Changed { was, now } => write!(
                f,
                "it was {} when the package was loaded and is now {}",
                was.as_str(),
                now.as_str()
            ),
            ImageError::Decode(error) => write!(f, "cannot decode the image: {error}"),
            ImageError::Encode(format) => write!(f, "cannot encode a {}", format_name(*format)),
            ImageError::InvalidSettings(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ImageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImageError::Decode(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for MicroError {
    /// The message, with every control and format character it quotes (from
    /// a file name or a package) made visible. The fields keep the raw text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::text::shown(&Message(self).to_string()))
    }
}

/// [`MicroError`]'s message before its controls are made visible.
struct Message<'a>(&'a MicroError);

/// `path: `, when there is a path.
fn at(f: &mut fmt::Formatter<'_>, path: &str) -> fmt::Result {
    if path.is_empty() {
        Ok(())
    } else {
        write!(f, "{path}: ")
    }
}

impl fmt::Display for Message<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            MicroError::InvalidName(name) => write!(
                f,
                "invalid micro asset name {name:?}: use lowercase letters, digits, `_` and `-`, \
                 with `/` between namespaces"
            ),
            MicroError::InvalidSize(message)
            | MicroError::InvalidAlt(message)
            | MicroError::InvalidFallback(message) => f.write_str(message),
            MicroError::Manifest { path, problem } => {
                at(f, path)?;
                write!(f, "{problem}")
            }
            MicroError::UnsupportedSchema {
                path,
                found,
                supported,
            } => {
                write!(f, "{path}: schema_version {found} needs ")?;
                if found > supported.end() {
                    f.write_str("a newer reader")?;
                } else {
                    f.write_str("an older reader")?;
                }
                if supported.start() == supported.end() {
                    write!(f, "; this release reads {}", supported.start())
                } else {
                    write!(
                        f,
                        "; this release reads {} to {}",
                        supported.start(),
                        supported.end()
                    )
                }
            }
            MicroError::NeedsNewerReader { path, key, value } => {
                at(f, path)?;
                if key == "size" {
                    write!(
                        f,
                        "size {value} is larger than this release's {}x{}",
                        crate::MAX_COLS,
                        crate::MAX_ROWS
                    )?;
                } else {
                    write!(f, "{key} {value:?} is not one this release reads")?;
                }
                f.write_str("; the package needs a newer reader")
            }
            MicroError::Limit {
                path,
                limit,
                value,
                max,
            } => {
                at(f, path)?;
                match (limit, value) {
                    (LimitKind::Entries, _) => write!(f, "more than {max} entries"),
                    (LimitKind::Frames, _) => write!(f, "more than {max} frames"),
                    (LimitKind::Packages, _) => write!(f, "more than {max} packages"),
                    (LimitKind::LayerPackages, _) => {
                        write!(f, "more than {max} packages and packs in the layer")
                    }
                    (LimitKind::TotalBytes, _) => write!(
                        f,
                        "the package or pack holds more than {max} bytes uncompressed"
                    ),
                    (LimitKind::LayerBytes, _) => {
                        write!(f, "the layer's packages hold more than {max} bytes in all")
                    }
                    (LimitKind::Dimension | LimitKind::SourceDimension, Some(value)) => {
                        write!(f, "{value} pixels on a side; the limit is {max}")
                    }
                    (LimitKind::Dimension | LimitKind::SourceDimension, None) => {
                        write!(f, "more than {max} pixels on a side")
                    }
                    (LimitKind::DecodedBytes, Some(value)) => {
                        write!(f, "{value} bytes decoded; the limit is {max}")
                    }
                    (LimitKind::FittedBytes, _) => {
                        write!(f, "the fitted frames take more than {max} bytes")
                    }
                    (_, Some(value)) => {
                        write!(f, "{value} bytes; it may be no larger than {max} bytes")
                    }
                    (_, None) => write!(f, "larger than {max} bytes"),
                }
            }
            MicroError::UnsafePath { path, reason } => {
                write!(f, "unsafe path {path:?}: {reason}")
            }
            MicroError::Image { path, source } => {
                at(f, path)?;
                write!(f, "{source}")
            }
            MicroError::UnknownAsset(name) => write!(f, "unknown micro asset {name:?}"),
            MicroError::Io { path, source } => {
                at(f, path)?;
                write!(f, "{source}")
            }
        }
    }
}

impl std::error::Error for MicroError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MicroError::Io { source, .. } => Some(source.as_ref()),
            MicroError::Image { source, .. } => Some(source),
            MicroError::Manifest {
                problem: ManifestProblem::Value(error),
                ..
            } => Some(error.as_ref()),
            _ => None,
        }
    }
}
