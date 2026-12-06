//! The crate's errors: one enum per step, each `#[non_exhaustive]` so a
//! later release can add a reason without a breaking change. Where a
//! failure has a cause (an I/O error, the JSON reader's, a transport's), it
//! is kept as the error's [`source`](std::error::Error::source), shared
//! (`Arc`) so the error stays `Clone`; those errors are not `PartialEq`.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::keys::KeyId;
use crate::listing::Kind;

/// A shared cause, kept as an error's source.
pub(crate) type Cause = Arc<dyn std::error::Error + Send + Sync>;

/// Why a minisign signature was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignatureError {
    /// Not a minisign signature file.
    Malformed,
    /// The legacy unhashed algorithm (`Ed`), which this client refuses.
    LegacyAlgorithm,
    /// An algorithm minisign does not define.
    UnsupportedAlgorithm,
    /// Made by a key other than the one trusted for it: refused before the
    /// signature is checked.
    WrongKeyId {
        /// The key id trusted for it.
        expected: KeyId,
        /// The key id that made the signature.
        found: KeyId,
    },
    /// The signature does not verify.
    Invalid,
    /// The trusted comment (which the signature covers) is not the one this
    /// document needs, so the signature belongs to another document.
    TrustedComment {
        /// The comment this document needs.
        expected: String,
        /// The comment the signature has.
        found: String,
    },
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignatureError::Malformed => f.write_str("not a minisign signature"),
            SignatureError::LegacyAlgorithm => f.write_str(
                "the signature uses minisign's legacy unhashed algorithm, which is refused",
            ),
            SignatureError::UnsupportedAlgorithm => f.write_str("an unknown signature algorithm"),
            SignatureError::WrongKeyId { expected, found } => {
                write!(
                    f,
                    "signed by key {found}, but only key {expected} is trusted for it"
                )
            }
            SignatureError::Invalid => f.write_str("the signature does not verify"),
            SignatureError::TrustedComment { expected, found } => {
                write!(f, "the trusted comment is {found:?}, expected {expected:?}")
            }
        }
    }
}

impl std::error::Error for SignatureError {}

/// Why a key or a generation of the key chain was refused.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum KeyChainError {
    /// Not a minisign public key.
    BadKey(String),
    /// A `keys-N.json` document is malformed.
    #[non_exhaustive]
    BadKeysFile {
        /// What is wrong.
        message: String,
        /// The JSON reader's error, when it failed.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
    /// A `keys-N.json` format this release does not read.
    UnsupportedSchema(u64),
    /// A rotation's signature failed.
    Signature {
        /// Which generation's rotation.
        generation: u64,
        /// `main` or `backup`.
        which: &'static str,
        /// Why its signature failed.
        source: SignatureError,
    },
    /// A generation out of order.
    GenerationOrder {
        /// The generation that should come next.
        expected: u64,
        /// The generation found.
        found: u64,
    },
    /// A generation signed by the backup key alone that does not revoke and
    /// replace the main key.
    MainSignatureRequired {
        /// The generation.
        generation: u64,
    },
    /// A generation signed by the backup key alone that changes the backup
    /// key: that needs the main key's signature too.
    BackupReplacedWithoutMain {
        /// The generation.
        generation: u64,
    },
    /// A generation that names a revoked key as one of its own.
    RevokedKey(KeyId),
}

impl fmt::Display for KeyChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyChainError::BadKey(message) | KeyChainError::BadKeysFile { message, .. } => {
                f.write_str(message)
            }
            KeyChainError::UnsupportedSchema(version) => write!(
                f,
                "keys file schema_version {version} is not supported; update rs-rich"
            ),
            KeyChainError::Signature {
                generation,
                which,
                source,
            } => write!(
                f,
                "keys generation {generation}: the {which} signature: {source}"
            ),
            KeyChainError::GenerationOrder { expected, found } => {
                write!(f, "expected keys generation {expected}, found {found}")
            }
            KeyChainError::MainSignatureRequired { generation } => write!(
                f,
                "keys generation {generation} has no main-key signature and does not replace a revoked main key"
            ),
            KeyChainError::BackupReplacedWithoutMain { generation } => write!(
                f,
                "keys generation {generation} replaces the backup key without the main key's signature"
            ),
            KeyChainError::RevokedKey(id) => write!(f, "key {id} is revoked"),
        }
    }
}

impl KeyChainError {
    pub(crate) fn bad_keys_file(message: impl Into<String>) -> Self {
        KeyChainError::BadKeysFile {
            message: message.into(),
            source: None,
        }
    }
}

impl std::error::Error for KeyChainError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            KeyChainError::Signature { source, .. } => Some(source),
            KeyChainError::BadKeysFile {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// Why an index was refused.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum IndexError {
    /// `index.json.minisig` failed.
    Signature(SignatureError),
    /// The trusted comment is not `rs-rich-marketplace index serial=N`.
    TrustedComment(String),
    /// `index.json` is not a valid index.
    #[non_exhaustive]
    Invalid {
        /// What is wrong.
        message: String,
        /// The JSON reader's error, when it failed.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
    /// An index format this release does not read.
    UnsupportedSchema(u64),
    /// The signature names one serial and the index another.
    SerialMismatch {
        /// The serial in the signature's trusted comment.
        signed: u64,
        /// The serial in `index.json`.
        index: u64,
    },
    /// Older than the last index this client accepted.
    Rollback {
        /// This index's serial.
        serial: u64,
        /// The serial of the last index accepted.
        last: u64,
    },
    /// The same serial as the last accepted index, but different bytes.
    SerialReused {
        /// The serial.
        serial: u64,
    },
    /// Past its `expires`.
    Expired {
        /// When it expired, as the index states it.
        expires: String,
    },
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexError::Signature(source) => write!(f, "index.json.minisig: {source}"),
            IndexError::TrustedComment(found) => {
                write!(
                    f,
                    "index.json.minisig: unexpected trusted comment {found:?}"
                )
            }
            IndexError::Invalid { message, .. } => write!(f, "index.json: {message}"),
            IndexError::UnsupportedSchema(version) => write!(
                f,
                "index.json: schema_version {version} is not supported; update rs-rich"
            ),
            IndexError::SerialMismatch { signed, index } => write!(
                f,
                "index.json has serial {index}, but its signature is for serial {signed}"
            ),
            IndexError::Rollback { serial, last } => write!(
                f,
                "index.json has serial {serial}, older than serial {last} already accepted (a rollback)"
            ),
            IndexError::SerialReused { serial } => write!(
                f,
                "index.json has serial {serial} again, with different contents"
            ),
            IndexError::Expired { expires } => {
                write!(
                    f,
                    "index.json expired at {expires}; refresh the marketplace"
                )
            }
        }
    }
}

impl IndexError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        IndexError::Invalid {
            message: message.into(),
            source: None,
        }
    }
}

impl std::error::Error for IndexError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            IndexError::Signature(source) => Some(source),
            IndexError::Invalid {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// Why a listing was refused.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ListingError {
    /// Not strict JSON.
    #[non_exhaustive]
    Json {
        /// What is wrong.
        message: String,
        /// The JSON reader's error, when it failed.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
    /// A listing format this release does not read.
    UnsupportedSchema(u64),
    /// A kind this release does not know.
    UnknownKind(String),
    /// Breaks the schema or a rule beyond it; `at` is the JSON path.
    Invalid {
        /// The JSON path.
        at: String,
        /// What is wrong there.
        message: String,
    },
    /// The index has no listing with this id.
    NotInIndex(String),
    /// The file's SHA-256 is not the one the index records.
    HashMismatch {
        /// The listing's id.
        id: String,
        /// The SHA-256 the index records.
        expected: String,
        /// The file's SHA-256.
        actual: String,
    },
    /// The listing's `id` is not the key the index files it under.
    IdMismatch {
        /// The key the index files it under.
        filed: String,
        /// The listing's own `id`.
        found: String,
    },
}

impl fmt::Display for ListingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ListingError::Json { message, .. } => write!(f, "listing: {message}"),
            ListingError::UnsupportedSchema(version) => write!(
                f,
                "listing schema_version {version} is not supported; update rs-rich"
            ),
            ListingError::UnknownKind(kind) => {
                write!(
                    f,
                    "listing kind {kind:?} is not known to this release; update rs-rich"
                )
            }
            ListingError::Invalid { at, message } => write!(f, "listing {at}: {message}"),
            ListingError::NotInIndex(id) => write!(f, "no listing {id:?} in the index"),
            ListingError::HashMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "listing {id}: SHA-256 is {actual}, but the index records {expected}"
            ),
            ListingError::IdMismatch { filed, found } => {
                write!(f, "listing filed as {filed:?} has id {found:?}")
            }
        }
    }
}

impl std::error::Error for ListingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ListingError::Json {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// Why a host cannot use a version.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Incompatibility {
    /// A WASM plugin built for another ABI major.
    Abi {
        /// The ABI it was built for, `(major, minor)`.
        required: (u32, u32),
        /// This host's ABI, `(major, minor)`.
        host: (u32, u32),
    },
    /// A capability kind this host does not know: a WASM one of a newer
    /// ABI minor, or a crate one a newer release added.
    UnknownCapability {
        /// The kind.
        kind: String,
    },
    /// A permission this host does not know, which a newer release added.
    UnknownPermission {
        /// The permission.
        permission: String,
    },
    /// A crate built against an rs-rich-plugin-api this host does not have.
    PluginApi {
        /// Its requirement on rs-rich-plugin-api.
        required: semver::VersionReq,
        /// The rs-rich-plugin-api version this host is built with.
        host: semver::Version,
    },
    /// A micro pack of another pack schema.
    MicroSchema {
        /// The pack schema it has.
        required: u64,
        /// The newest pack schema this host reads.
        host: u64,
    },
    /// A theme of another theme format.
    ThemeFormat {
        /// The theme format it has.
        required: u64,
        /// The theme format this host reads.
        host: u64,
    },
    /// An agent speaking another Agent Client Protocol version.
    Acp {
        /// The ACP version it speaks.
        required: u64,
        /// The ACP version this host speaks.
        host: u64,
    },
}

impl Incompatibility {
    /// Whether a newer host would load it (rather than an older one).
    pub fn needs_newer_host(&self) -> bool {
        match self {
            Incompatibility::Abi { required, host } => required.0 > host.0,
            Incompatibility::UnknownCapability { .. }
            | Incompatibility::UnknownPermission { .. } => true,
            Incompatibility::PluginApi { required, host } => *host < lower_bound(required),
            Incompatibility::MicroSchema { required, host }
            | Incompatibility::ThemeFormat { required, host }
            | Incompatibility::Acp { required, host } => required > host,
        }
    }
}

/// The lowest version `requirement` admits, ignoring pre-releases: the
/// highest of its comparators' own lower bounds (`<` and `<=` have none).
fn lower_bound(requirement: &semver::VersionReq) -> semver::Version {
    use semver::Op;
    let mut lowest = semver::Version::new(0, 0, 0);
    for c in &requirement.comparators {
        let (minor, patch) = (c.minor.unwrap_or(0), c.patch.unwrap_or(0));
        let bound = match c.op {
            Op::Less | Op::LessEq => continue,
            Op::Greater => match (c.minor, c.patch) {
                (None, _) => semver::Version::new(c.major + 1, 0, 0),
                (Some(minor), None) => semver::Version::new(c.major, minor + 1, 0),
                (Some(minor), Some(patch)) => semver::Version::new(c.major, minor, patch + 1),
            },
            _ => semver::Version::new(c.major, minor, patch),
        };
        if bound > lowest {
            lowest = bound;
        }
    }
    lowest
}

impl fmt::Display for Incompatibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Incompatibility::Abi { required, host } => write!(
                f,
                "needs plugin ABI {}.{}, this host loads ABI {}.x",
                required.0, required.1, host.0
            ),
            Incompatibility::UnknownCapability { kind } => {
                write!(
                    f,
                    "declares capability kind {kind:?}, which this host does not know"
                )
            }
            Incompatibility::UnknownPermission { permission } => {
                write!(
                    f,
                    "asks for permission {permission:?}, which this host does not know"
                )
            }
            Incompatibility::PluginApi { required, host } => {
                write!(
                    f,
                    "needs rs-rich-plugin-api {required}, this host has {host}"
                )
            }
            Incompatibility::MicroSchema { required, host } => {
                write!(
                    f,
                    "needs micro pack schema {required}, this host reads {host}"
                )
            }
            Incompatibility::ThemeFormat { required, host } => {
                write!(f, "needs theme format {required}, this host reads {host}")
            }
            Incompatibility::Acp { required, host } => {
                write!(
                    f,
                    "speaks ACP version {required}, this client speaks {host}"
                )
            }
        }
    }
}

impl std::error::Error for Incompatibility {}

/// Why no version was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResolveError {
    /// The exact version asked for is not listed.
    NoSuchVersion {
        /// The package id.
        id: String,
        /// The version asked for.
        version: String,
    },
    /// The exact version asked for is yanked.
    Yanked {
        /// The package id.
        id: String,
        /// The version asked for.
        version: String,
        /// Why it was yanked.
        reason: String,
    },
    /// The exact version asked for does not suit this host.
    Incompatible {
        /// The package id.
        id: String,
        /// The version asked for.
        version: String,
        /// Why it does not suit this host.
        reason: Incompatibility,
    },
    /// No version suits this host. `newer_host_needed` names the newest one
    /// skipped because it needs a newer host, if any.
    NoCandidate {
        /// The package id.
        id: String,
        /// The newest version skipped for needing a newer host, if any.
        newer_host_needed: Option<String>,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::NoSuchVersion { id, version } => {
                write!(f, "{id} has no version {version}")
            }
            ResolveError::Yanked {
                id,
                version,
                reason,
            } => write!(f, "{id} {version} is yanked: {reason}"),
            ResolveError::Incompatible {
                id,
                version,
                reason,
            } => write!(f, "{id} {version} {reason}"),
            ResolveError::NoCandidate {
                id,
                newer_host_needed: Some(version),
            } => write!(
                f,
                "no version of {id} suits this host; {version} and newer need a newer rs-rich"
            ),
            ResolveError::NoCandidate { id, .. } => {
                write!(f, "no version of {id} suits this host")
            }
        }
    }
}

impl std::error::Error for ResolveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ResolveError::Incompatible { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

/// Why a download failed.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum FetchError {
    /// Not an `https://` URL (or a redirect away from HTTPS).
    NotHttps {
        /// The URL.
        url: String,
    },
    /// Longer than the most it may be.
    TooLarge {
        /// The URL.
        url: String,
        /// The most it may be, in bytes.
        limit: u64,
    },
    /// The server answered with an error status.
    Status {
        /// The URL.
        url: String,
        /// The HTTP status.
        status: u16,
    },
    /// Nothing at that URL (an in-memory transport).
    NotFound {
        /// The URL.
        url: String,
    },
    /// The connection or read failed. Built with [`FetchError::transport`].
    #[non_exhaustive]
    Transport {
        /// The URL.
        url: String,
        /// What failed.
        message: String,
        /// The transport's own error, if it has one.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::NotHttps { url } => write!(f, "{url}: only https:// downloads are allowed"),
            FetchError::TooLarge { url, limit } => {
                write!(f, "{url}: larger than the {limit} bytes declared")
            }
            FetchError::Status { url, status } => write!(f, "{url}: HTTP status {status}"),
            FetchError::NotFound { url } => write!(f, "{url}: not found"),
            FetchError::Transport { url, message, .. } => write!(f, "{url}: {message}"),
        }
    }
}

impl FetchError {
    /// The connection or read of `url` failed with `error`: its message is
    /// `error`'s, and `error` is its source. For a [`Transport`](crate::Transport)
    /// implementation.
    pub fn transport(
        url: impl Into<String>,
        error: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        let error: Cause = Arc::from(error.into());
        FetchError::Transport {
            url: url.into(),
            message: error.to_string(),
            source: Some(error),
        }
    }
}

impl std::error::Error for FetchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FetchError::Transport {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// Why an artifact failed its check by kind.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum CheckError {
    /// Not a WebAssembly module.
    NotWasm,
    /// The module's manifest differs from the listing.
    ManifestMismatch {
        /// The manifest field that differs.
        field: &'static str,
        /// What the listing says.
        expected: String,
        /// What the module's manifest says.
        found: String,
    },
    /// The micro pack's archive or `pack.json` is wrong.
    #[non_exhaustive]
    Pack {
        /// What is wrong.
        message: String,
        /// The archive reader's or JSON reader's error, when one failed.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
    /// The theme file does not parse.
    #[non_exhaustive]
    Theme {
        /// What is wrong.
        message: String,
        /// The theme parser's error, when it failed.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
    /// A check supplied by the host failed (the WASM sandbox, say). Built
    /// with [`CheckError::host`].
    Host(Arc<dyn std::error::Error + Send + Sync>),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckError::NotWasm => f.write_str("not a WebAssembly module"),
            CheckError::ManifestMismatch {
                field,
                expected,
                found,
            } => write!(
                f,
                "the manifest's {field} is {found}, the listing says {expected}"
            ),
            CheckError::Pack { message, .. } => write!(f, "micro pack: {message}"),
            CheckError::Theme { message, .. } => write!(f, "theme: {message}"),
            CheckError::Host(error) => error.fmt(f),
        }
    }
}

impl CheckError {
    /// A host's own check failed with `error` (an error, or a message):
    /// it is shown as `error` is, and its source is `error`'s.
    pub fn host(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        CheckError::Host(Arc::from(error.into()))
    }

    pub(crate) fn pack(message: impl Into<String>, source: Option<Cause>) -> Self {
        CheckError::Pack {
            message: message.into(),
            source,
        }
    }

    pub(crate) fn theme(message: impl Into<String>, source: Option<Cause>) -> Self {
        CheckError::Theme {
            message: message.into(),
            source,
        }
    }
}

impl std::error::Error for CheckError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CheckError::Pack {
                source: Some(source),
                ..
            }
            | CheckError::Theme {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            // Shown as the host's error is, so its cause is the next link.
            CheckError::Host(error) => error.source(),
            _ => None,
        }
    }
}

/// Why the lockfile, or a file it records, was refused.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum LockfileError {
    /// Reading or writing failed.
    Io {
        /// The file's path.
        path: PathBuf,
        /// What failed.
        source: Arc<std::io::Error>,
    },
    /// The lockfile is malformed.
    Invalid(String),
    /// A lockfile format this release does not read.
    UnsupportedSchema(u64),
    /// Nothing with this id is installed.
    NotInstalled(String),
    /// The installed file is missing.
    Missing {
        /// The package id.
        id: String,
        /// Where it should be.
        path: PathBuf,
    },
    /// The installed file changed on disk: it is not loaded.
    Mismatch {
        /// The package id.
        id: String,
        /// The SHA-256 the lockfile records.
        expected: String,
        /// The file's SHA-256 now.
        actual: String,
    },
}

impl fmt::Display for LockfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockfileError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            LockfileError::Invalid(message) => write!(f, "lockfile: {message}"),
            LockfileError::UnsupportedSchema(version) => write!(
                f,
                "lockfile schema_version {version} is not supported; update rs-rich"
            ),
            LockfileError::NotInstalled(id) => write!(f, "{id} is not installed"),
            LockfileError::Missing { id, path } => {
                write!(f, "{id}: the installed file {} is missing", path.display())
            }
            LockfileError::Mismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "{id}: the installed file's SHA-256 is {actual}, the lockfile records {expected}; it changed on disk and is not loaded"
            ),
        }
    }
}

impl std::error::Error for LockfileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LockfileError::Io { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// Why an install failed. Nothing is written unless every check passed.
#[derive(Debug)]
#[non_exhaustive]
pub enum InstallError {
    /// A crate or an agent, which is listed only.
    NotInstallable {
        /// The package id.
        id: String,
        /// Its kind.
        kind: Kind,
    },
    /// The listing was read through another index than the one given.
    OtherIndex {
        /// The package id.
        id: String,
        /// The serial of the index the listing was read through.
        listing_serial: u64,
        /// The serial of the index given.
        index_serial: u64,
    },
    /// The index is not usable (expired, say).
    Index(IndexError),
    /// The listing is not the one the index names.
    Listing(ListingError),
    /// The version is yanked or does not suit this host.
    Resolve(ResolveError),
    /// The download failed.
    Fetch(FetchError),
    /// The download's size is not the declared size.
    SizeMismatch {
        /// The declared size, in bytes.
        expected: u64,
        /// The download's size, in bytes.
        actual: u64,
    },
    /// The download's SHA-256 is not the listed one.
    HashMismatch {
        /// The listed SHA-256.
        expected: String,
        /// The download's SHA-256.
        actual: String,
    },
    /// The artifact failed its check by kind.
    Check(CheckError),
    /// Writing the file or the lockfile failed.
    Lockfile(LockfileError),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::NotInstallable { id, kind } => {
                write!(f, "{id} ({kind}) is listed only and never installed")
            }
            InstallError::OtherIndex {
                id,
                listing_serial,
                index_serial,
            } => write!(
                f,
                "{id}: the listing was read through index serial {listing_serial}, not the index given (serial {index_serial})"
            ),
            InstallError::Index(e) => e.fmt(f),
            InstallError::Listing(e) => e.fmt(f),
            InstallError::Resolve(e) => e.fmt(f),
            InstallError::Fetch(e) => e.fmt(f),
            InstallError::SizeMismatch { expected, actual } => write!(
                f,
                "the download is {actual} bytes, the listing declares {expected}"
            ),
            InstallError::HashMismatch { expected, actual } => write!(
                f,
                "the download's SHA-256 is {actual}, the listing records {expected}"
            ),
            InstallError::Check(e) => e.fmt(f),
            InstallError::Lockfile(e) => e.fmt(f),
        }
    }
}

/// The wrapping variants are transparent: shown as the error they wrap,
/// whose own source is theirs, so a chain does not say it twice.
impl std::error::Error for InstallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            InstallError::Index(e) => e.source(),
            InstallError::Listing(e) => e.source(),
            InstallError::Resolve(e) => e.source(),
            InstallError::Fetch(e) => e.source(),
            InstallError::Check(e) => e.source(),
            InstallError::Lockfile(e) => e.source(),
            _ => None,
        }
    }
}

impl From<IndexError> for InstallError {
    fn from(e: IndexError) -> Self {
        InstallError::Index(e)
    }
}

impl From<ListingError> for InstallError {
    fn from(e: ListingError) -> Self {
        InstallError::Listing(e)
    }
}

impl From<ResolveError> for InstallError {
    fn from(e: ResolveError) -> Self {
        InstallError::Resolve(e)
    }
}

impl From<FetchError> for InstallError {
    fn from(e: FetchError) -> Self {
        InstallError::Fetch(e)
    }
}

impl From<CheckError> for InstallError {
    fn from(e: CheckError) -> Self {
        InstallError::Check(e)
    }
}

impl From<LockfileError> for InstallError {
    fn from(e: LockfileError) -> Self {
        InstallError::Lockfile(e)
    }
}

/// Why `agents.json` was refused. An entry that breaks its listing's rules
/// is not an error: it is left out (see
/// [`AgentList::skipped`](crate::AgentList::skipped)).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum AgentsError {
    /// Reading or writing the file failed.
    Io {
        /// The file's path.
        path: PathBuf,
        /// What failed.
        source: Arc<std::io::Error>,
    },
    /// The file is not an agents list (not JSON, say).
    Invalid(String),
    /// An `agents.json` format this release does not read.
    UnsupportedSchema(u64),
}

impl fmt::Display for AgentsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentsError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            AgentsError::Invalid(message) => write!(f, "agents.json: {message}"),
            AgentsError::UnsupportedSchema(version) => write!(
                f,
                "agents.json schema_version {version} is not supported; update rs-rich"
            ),
        }
    }
}

impl std::error::Error for AgentsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AgentsError::Io { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    #[test]
    fn causes_are_kept_as_sources_and_said_once() {
        let json = crate::listing::Listing::parse_unverified(b"{").unwrap_err();
        assert!(matches!(json, ListingError::Json { .. }));
        assert!(json.source().is_some());

        let io = LockfileError::Io {
            path: PathBuf::from("/x/marketplace.lock.json"),
            source: Arc::new(std::io::Error::other("disk full")),
        };
        assert_eq!(io.to_string(), "/x/marketplace.lock.json: disk full");
        assert_eq!(io.source().unwrap().to_string(), "disk full");
        // Wrapped, it is shown as the inner error, whose source is next.
        let install = InstallError::from(io.clone());
        assert_eq!(install.to_string(), io.to_string());
        assert_eq!(install.source().unwrap().to_string(), "disk full");

        let fetch = FetchError::transport("https://e.test/a", std::io::Error::other("reset"));
        assert_eq!(fetch.to_string(), "https://e.test/a: reset");
        assert_eq!(fetch.source().unwrap().to_string(), "reset");

        let host = CheckError::host("the module does not load");
        assert_eq!(host.to_string(), "the module does not load");
        let chained = CheckError::host(InstallError::from(io));
        assert_eq!(chained.source().unwrap().to_string(), "disk full");

        let theme = crate::check::check_theme(b"no styles here").unwrap_err();
        assert!(matches!(theme, CheckError::Theme { .. }));
        assert!(theme.source().is_some());
        let pack = crate::check::check_pack_json(b"not a zip", "a", "1.0.0").unwrap_err();
        assert!(pack.source().is_some());
    }

    #[test]
    fn not_installable_names_its_kind() {
        let error = InstallError::NotInstallable {
            id: "echo".into(),
            kind: Kind::Agent,
        };
        assert_eq!(
            error.to_string(),
            "echo (agent) is listed only and never installed"
        );
    }
}
