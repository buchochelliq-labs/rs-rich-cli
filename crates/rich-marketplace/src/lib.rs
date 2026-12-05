//! The client side of the rs-rich plugin marketplace.
//!
//! The marketplace (`buchochelliq-labs/rs-rich-marketplace`) stores where each
//! artifact is and what it hashes to, never the artifact. This crate reads it
//! and installs from it, following the contract in
//! [docs/design/marketplace.md](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/marketplace.md):
//!
//! 1. **Keys** ([`KeySet`]): the trusted generation of the main and backup
//!    keys, and [`KeySet::walk`] to accept later generations one at a time.
//! 2. **The index** ([`verify_index`]): `index.json.minisig` by the main key
//!    (minisign's hashed `ED` algorithm only, the key id checked first), the
//!    trusted comment's serial, the `schema_version`, a rollback against the
//!    last accepted serial, and the expiry.
//! 3. **Listings** ([`VerifiedIndex::read_listing`]): each file's SHA-256
//!    against the index, then the format and the rules beyond the schema.
//!    Only this makes a [`VerifiedListing`], and only a version of one (a
//!    [`VerifiedVersion`]) installs or is recorded.
//! 4. **Resolution** ([`resolve`]): the newest version that is not yanked and
//!    that the host loads, by the loaders' rules, against the versions the
//!    host passes in ([`Host::new`]).
//! 5. **Install** ([`Installer`]): an HTTPS download within the declared
//!    size through a [`Transport`], the SHA-256, a check by kind, an atomic
//!    move into place and the [`Lockfile`].
//! 6. **Load** ([`InstallDir::load`], [`Lockfile::verify`]): each run reads
//!    an installed file only after checking it against the lockfile, which
//!    only an install or a removal writes.
//! 7. **Agents** ([`AgentList`]): an `agent` listing is never installed; its
//!    verified launch command is recorded in `agents.json` for an ACP client
//!    (Cornacai) to offer, and what to install is left to the user.
//!
//! There is no terminal code here: `rich plugin` in rs-rich-cli prompts,
//! prints and decides. Time is passed in (`now`), so callers and tests
//! control expiry.
//!
//! ```no_run
//! use std::time::SystemTime;
//! use rich_marketplace::{resolve, verify_index, Host, Installer, KeySet, Request, Transport};
//! # fn run(transport: impl Transport, host: Host, index: &[u8], sig: &str, listing: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
//! let keys = KeySet::official()?;
//! let index = verify_index(&keys, index, sig, None, SystemTime::now())?;
//! let listing = index.read_listing("shout", listing)?;
//! let version = resolve(&listing, &host, &Request::Newest)?;
//! let installer = Installer::new("/home/me/.local/share/rich/plugins", transport, host.clone());
//! installer.install(&index, version, SystemTime::now())?;
//! let bytes = installer.dir().load("shout")?; // checked against the lockfile
//! # let _ = bytes; Ok(()) }
//! ```

#![warn(missing_docs)]

#[cfg(feature = "http")]
#[doc(hidden)]
pub mod __private;
#[cfg(feature = "http")]
use __private::{redirect, tls};
mod agents;
mod check;
mod error;
mod index;
mod install;
mod keys;
mod listing;
mod lockfile;
mod resolve;
mod transport;
mod util;

pub use agents::{AGENTS_FILE_NAME, AGENTS_SCHEMA_VERSION, AgentList, ListedAgent};
pub use check::{
    ArtifactChecker, BuiltinChecks, WasmExpectation, WasmManifest, check_pack_json, check_theme,
    check_wasm_header, compare_wasm_manifest,
};
pub use error::{
    AgentsError, CheckError, FetchError, Incompatibility, IndexError, InstallError, KeyChainError,
    ListingError, LockfileError, ResolveError, SignatureError,
};
pub use index::{
    AcceptedIndex, INDEX_COMMENT_PREFIX, INDEX_SCHEMA_VERSION, IndexEntry, VerifiedIndex,
    VerifiedListing, VerifiedVersion, verify_index,
};
pub use install::{InstallDir, Installer};
pub use keys::{
    KEYS_COMMENT_PREFIX, KEYS_SCHEMA_VERSION, KeyId, KeySet, Rotation, RotationKind, TrustedKey,
};
pub use listing::{
    AgentInfo, Artifact, Capability, CrateInfo, Kind, LISTING_SCHEMA_VERSION,
    LISTING_SCHEMA_VERSIONS, ListedVersion, Listing, MAX_RECOMMENDED_NOTE, OFFICIAL_PREFIX,
    Recommended, Requires, Tier,
};
pub use lockfile::{
    LOCKFILE_NAME, LOCKFILE_SCHEMA_VERSION, LockEntry, Lockfile, create_private_dir_all,
};
pub use resolve::{ACP_VERSION, Host, MICRO_SCHEMA_VERSION, Request, THEME_FORMAT, resolve};
#[cfg(feature = "http")]
pub use transport::HttpsTransport;
pub use transport::{MemoryTransport, Transport, require_https};

/// Re-exported so callers name versions with the same type.
pub use semver;
