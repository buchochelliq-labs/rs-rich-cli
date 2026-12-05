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
//! # What is verified, and by whom
//!
//! On the path above, with the official trust root, nothing a caller
//! passes can make the crate install bytes other than the ones the signed
//! index pins: the index is verified against the keys, a listing is a
//! [`VerifiedListing`] only if its SHA-256 is the index's, and
//! [`Installer::install`] takes only a version of one, read through the
//! index it is given, and installs only bytes of the listed size and
//! SHA-256, into a path made from the id by the name rule.
//!
//! Some calls deliberately relax a check, for a caller that needs it. Each
//! says so in a `# Security` section; none of them relaxes the SHA-256:
//!
//! | call | what it relaxes | for |
//! |---|---|---|
//! | [`verify_index`] with `last: None` | the rollback check (a first use) | a host's first open of a marketplace; the host keeps rollback memory ([`AcceptedIndex`]) |
//! | `now` in [`verify_index`], [`VerifiedIndex::check_fresh`], [`Installer::install`] | the expiry, against the caller's clock | `SystemTime::now()` in a host; fixed times in tests |
//! | [`KeySet::new`], [`KeySet::from_json`] | the compiled trust root ([`KeySet::official`]) | a private marketplace, tests |
//! | [`Listing::parse_unverified`] | the index and the hash | drafts (`rich plugin publish`); nothing installs its result |
//! | a custom [`Transport`], [`MemoryTransport`] | TLS (the crate still checks `https://`, the size and the SHA-256 itself) | a local mirror, tests |
//! | a custom [`ArtifactChecker`] | the check by kind (WASM header, `pack.json`, theme parse); never the size or SHA-256 | a host's WASM sandbox |
//! | [`Host`]'s fields and setters | which versions count as loadable (resolution, not trust) | the host's own versions, tests |
//!
//! # The formats and what each promises
//!
//! | format | version field | written by | read by |
//! |---|---|---|---|
//! | `index.json` | `schema_version` [`INDEX_SCHEMA_VERSION`] | the marketplace's `build_index.py` | this crate |
//! | `index.json.minisig` | none: minisign `ED`, trusted comment [`INDEX_COMMENT_PREFIX`]`N` | the marketplace's signing workflow | this crate |
//! | `packages/<id>.json` | `schema_version` [`LISTING_SCHEMA_VERSIONS`] | listing authors (`rich plugin publish`, `add_crate_version.py`), checked by `scripts/validate_marketplace.py` | this crate, the validator |
//! | `keys/keys-N.json` and its `.main.minisig`/`.backup.minisig` | `schema_version` [`KEYS_SCHEMA_VERSION`]; trusted comment [`KEYS_COMMENT_PREFIX`]`N` | the maintainer | this crate |
//! | `marketplace.lock.json` | `schema_version` [`LOCKFILE_SCHEMA_VERSION`] | this crate | this crate |
//! | `agents.json` | `schema_version` [`AGENTS_SCHEMA_VERSION`] | this crate | this crate, Cornacai |
//!
//! The promise, for 1.x:
//!
//! - **Within a schema version**, an optional key may be added, and a
//!   reader ignores keys it does not know. A new required key, or a changed
//!   meaning, is a new schema version. A listing value a newer release may
//!   add (a capability kind, a permission) is kept, and resolution skips
//!   that version as needing a newer host; a new kind is refused per
//!   listing, and a new tier is a new schema version. The lockfile keeps
//!   what it does not know when it is rewritten: unknown keys, and entries
//!   of an unknown kind or tier, which are skipped on load
//!   ([`Lockfile::skipped`]).
//! - **A 1.x reader keeps reading every schema version 1.0 read.** A new
//!   schema version is read beside the old one, in a minor release.
//! - **Frozen for 1.x**, since nothing versions them and a change would
//!   refuse every older client: the trusted-comment strings, minisign's
//!   `ED` algorithm, the 16-hex-digit key id spelling, the
//!   `packages/<id>.json` path rule and the 1 MiB document limit.
//! - The constants that name a host value ([`MICRO_SCHEMA_VERSION`],
//!   [`THEME_FORMAT`], [`ACP_VERSION`], [`Kind::max_artifact_bytes`],
//!   [`MAX_RECOMMENDED_NOTE`]) change only with the format they describe;
//!   a change to [`OFFICIAL_PREFIX`] is a major release.
//!
//! A golden document per format, in the crate's `tests/formats/`, pins
//! this: each is read back, and the lockfile and `agents.json` are written
//! back byte for byte.
//!
//! # Boundaries
//!
//! - **This crate** verifies, resolves and installs. It holds no state of
//!   its own beyond the install directory's lockfile and `agents.json`.
//! - **A host** (rs-rich-cli's `rich plugin`) prompts, prints and decides,
//!   and keeps its own state: in rs-rich-cli, `marketplace.state.json`, with
//!   the last index accepted per trust root (rollback memory, built on
//!   [`AcceptedIndex`]), the key generations reached from each trust root,
//!   and the disabled packages. That state is the host's format, not a
//!   promise of this crate; another host keeps its own.
//! - **The formats' specification** lives in rs-rich-cli's repository:
//!   `schemas/marketplace/*.schema.json`, `scripts/validate_marketplace.py`
//!   and the shared `schemas/marketplace/examples/`, which this crate's tests
//!   and the validator both run over. A format change is one change to all
//!   four. The marketplace repository runs that validator, pinned, and its
//!   tooling is kept in `docs/marketplace-repo/` there.
//!
//! # Stability
//!
//! The crate follows SemVer. Its API names no type of rs-rich-plugin-api
//! or rs-rich: a host passes its versions in ([`Host::new`]), so a major of
//! either is not a major of this crate. Its one public dependency is
//! [`semver`], re-exported whole: it follows semver 1.x, and an
//! incompatible `semver` major would be a major of this crate. The hidden
//! `__private` module (behind `http`), which names `ureq` types, is outside
//! SemVer; rs-rich-cli, its one user, requires this crate at its exact
//! version.
//!
//! ```no_run
//! use std::time::SystemTime;
//! use rich_marketplace::{resolve, verify_index, Host, Installer, KeySet, Request, Transport};
//! # fn run(transport: impl Transport, host: Host, index: &[u8], sig: &str, listing: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
//! let keys = KeySet::official();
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

/// Re-exported so callers name versions and requirements with the same
/// types. It follows semver 1.x: see [Stability](crate#stability).
pub use semver;
