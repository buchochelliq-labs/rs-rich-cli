//! Errors.

use std::fmt;
use std::ops::RangeInclusive;

/// Why an asset, a package or a lookup was rejected. Messages name the
/// offending value and, where it helps, what would be accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicroError {
    /// A name outside `[a-z0-9_-]` segments joined by `/`.
    InvalidName(String),
    /// A cell size that is not allowed (zero, more than 4 columns, or more
    /// than 2 rows).
    InvalidSize(String),
    /// Alt text is mandatory and must be printable.
    InvalidAlt(String),
    /// A fallback that does not fit the asset's cells, or holds whitespace or
    /// control characters.
    InvalidFallback(String),
    /// A malformed or unsupported manifest or pack file.
    Manifest(String),
    /// A manifest or pack index whose `schema_version` this release does
    /// not read: written for a newer reader (or an older one this release
    /// no longer reads).
    UnsupportedSchema {
        /// The file, as it is named in messages.
        file: String,
        /// The `schema_version` it states.
        found: u64,
        /// The schema versions this release reads
        /// ([`SCHEMA_VERSIONS`](crate::package::SCHEMA_VERSIONS)).
        supported: RangeInclusive<u64>,
    },
    /// A value of a known key that this release does not know (a `kind`,
    /// or a `size` beyond 4×2): the package needs a newer reader. Only that
    /// package is refused; a pack still loads its others.
    NeedsNewerReader(String),
    /// A package that breaks a hard limit (sizes, dimensions, frames).
    Limit(String),
    /// A path that escapes the package: absolute, `..`, or a link out of it.
    UnsafePath(String),
    /// An image whose header could not be read or whose format is not allowed.
    Image(String),
    /// No asset of this name in any layer.
    UnknownAsset(String),
    /// An I/O or archive error, with the path it happened on.
    Io(String),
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
            | MicroError::InvalidFallback(message)
            | MicroError::Manifest(message)
            | MicroError::Limit(message)
            | MicroError::UnsafePath(message)
            | MicroError::Image(message)
            | MicroError::Io(message) => f.write_str(message),
            MicroError::UnsupportedSchema {
                file,
                found,
                supported,
            } => {
                write!(f, "{file}: schema_version {found} needs ")?;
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
            MicroError::NeedsNewerReader(message) => {
                write!(f, "{message}; the package needs a newer reader")
            }
            MicroError::UnknownAsset(name) => write!(f, "unknown micro asset {name:?}"),
        }
    }
}

impl std::error::Error for MicroError {}
