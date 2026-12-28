//! Installing a version: download, check, move into place, lock.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::agents::AgentList;
use crate::check::{ArtifactChecker, BuiltinChecks, WasmExpectation};
use crate::error::AgentsError;
use crate::error::{InstallError, ListingError, LockfileError, ResolveError};
use crate::index::{VerifiedIndex, VerifiedVersion};
use crate::listing::{Kind, Requires};
use crate::lockfile::{LOCKFILE_NAME, LockEntry, Lockfile, safe_path, write_atomically};
use crate::resolve::Host;
use crate::transport::{Transport, require_https};
use crate::util::{is_valid_name, sha256_hex};

/// An install directory: each package at `<root>/<id>/<file>`, the
/// lockfile at `<root>/`[`LOCKFILE_NAME`], and the agents recorded from the
/// marketplace at `<root>/`[`AGENTS_FILE_NAME`](crate::AGENTS_FILE_NAME).
///
/// What needs no download is here: reading and checking what is installed,
/// and removing it. [`Installer`] adds a transport to install.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InstallDir {
    root: PathBuf,
}

impl InstallDir {
    /// The install directory at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        InstallDir { root: root.into() }
    }

    /// The user's install directory, as rs-rich-cli and Cornacai find it:
    /// `RICH_PLUGIN_DIR`, else `%LOCALAPPDATA%\rich\plugins` on Windows,
    /// else `$XDG_DATA_HOME/rich/plugins` (an absolute one), else
    /// `~/.local/share/rich/plugins` (`HOME`, else `USERPROFILE`). `None`
    /// when none of these is set. An empty variable counts as unset.
    pub fn from_env() -> Option<InstallDir> {
        InstallDir::from_vars(|name| std::env::var_os(name))
    }

    /// [`from_env`](Self::from_env), reading the variables through `var`.
    fn from_vars(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<InstallDir> {
        let env = |name: &str| var(name).filter(|v| !v.is_empty());
        if let Some(dir) = env("RICH_PLUGIN_DIR") {
            return Some(InstallDir::new(dir));
        }
        if cfg!(windows)
            && let Some(local) = env("LOCALAPPDATA")
        {
            return Some(InstallDir::new(
                PathBuf::from(local).join("rich").join("plugins"),
            ));
        }
        if let Some(data) = env("XDG_DATA_HOME").map(PathBuf::from)
            && data.is_absolute()
        {
            return Some(InstallDir::new(data.join("rich").join("plugins")));
        }
        env("HOME")
            .or_else(|| env("USERPROFILE"))
            .map(|home| InstallDir::new(PathBuf::from(home).join(".local/share/rich/plugins")))
    }

    /// The directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The lockfile's path.
    pub fn lockfile_path(&self) -> PathBuf {
        self.root.join(LOCKFILE_NAME)
    }

    /// Read the lockfile; a missing one is empty.
    pub fn lockfile(&self) -> Result<Lockfile, LockfileError> {
        Lockfile::load(&self.lockfile_path())
    }

    /// Read package `id`'s file, checked against the lockfile: what a host
    /// does on every load. No network, and no index needed.
    ///
    /// ```
    /// use rich_marketplace::{InstallDir, LockfileError};
    ///
    /// # let root = std::env::temp_dir().join(format!("rich-marketplace-doc-load-{}", std::process::id()));
    /// let dir = InstallDir::new(&root);
    /// // Nothing installed yet.
    /// assert!(matches!(dir.load("solarized"), Err(LockfileError::NotInstalled(_))));
    /// assert_eq!(dir.lockfile()?.entries().count(), 0);
    /// # Ok::<(), LockfileError>(())
    /// ```
    pub fn load(&self, id: &str) -> Result<Vec<u8>, LockfileError> {
        self.lockfile()?.verify(&self.root, id)
    }

    /// The installed micro packs' files, for a host's micro registry
    /// (rs-rich-micro's `MicroRoots::packs`), so packs installed with
    /// `rich plugin install` load wherever micro assets do: every
    /// micro-pack entry of the lockfile, in id order, whose file still
    /// matches it. An entry whose file is missing or changed is left out
    /// (`rich plugin verify` names it); a missing lockfile is none.
    ///
    /// This crate keeps no other state: a host that can disable packages
    /// (rs-rich-cli does, in its own state file) filters these itself.
    ///
    /// ```
    /// use rich_marketplace::{InstallDir, LockfileError};
    ///
    /// # let root = std::env::temp_dir().join(format!("rich-marketplace-doc-packs-{}", std::process::id()));
    /// let dir = InstallDir::new(&root);
    /// assert!(dir.micro_packs()?.is_empty());
    /// # Ok::<(), LockfileError>(())
    /// ```
    pub fn micro_packs(&self) -> Result<Vec<PathBuf>, LockfileError> {
        let lockfile = self.lockfile()?;
        let mut entries: Vec<&LockEntry> = lockfile
            .entries()
            .filter(|entry| entry.kind() == Kind::MicroPack)
            .collect();
        entries.sort_by(|a, b| a.id().cmp(b.id()));
        Ok(entries
            .into_iter()
            .filter(|entry| entry.verify(&self.root).is_ok())
            .map(|entry| entry.file(&self.root))
            .collect())
    }

    /// Remove an installed package: its lockfile entry, then its file.
    pub fn remove(&self, id: &str) -> Result<LockEntry, LockfileError> {
        let mut lockfile = self.lockfile()?;
        let entry = lockfile
            .remove(id)
            .ok_or_else(|| LockfileError::NotInstalled(id.to_string()))?;
        lockfile.save(&self.lockfile_path())?;
        let _ = fs::remove_file(entry.file(&self.root));
        let _ = fs::remove_dir(self.root.join(entry.id()));
        Ok(entry)
    }

    /// `agents.json`'s path.
    pub fn agents_path(&self) -> PathBuf {
        AgentList::path(&self.root)
    }

    /// Read the agents recorded here; a missing file is an empty list.
    pub fn agents(&self) -> Result<AgentList, AgentsError> {
        AgentList::load(&self.root)
    }
}

impl From<PathBuf> for InstallDir {
    fn from(root: PathBuf) -> Self {
        InstallDir::new(root)
    }
}

impl From<&Path> for InstallDir {
    fn from(root: &Path) -> Self {
        InstallDir::new(root)
    }
}

impl From<&PathBuf> for InstallDir {
    fn from(root: &PathBuf) -> Self {
        InstallDir::new(root)
    }
}

impl From<&str> for InstallDir {
    fn from(root: &str) -> Self {
        InstallDir::new(root)
    }
}

impl From<String> for InstallDir {
    fn from(root: String) -> Self {
        InstallDir::new(root)
    }
}

/// Installs packages into an [`InstallDir`], downloading through a
/// [`Transport`] and resolving against a [`Host`].
#[derive(Debug)]
pub struct Installer<T, C = BuiltinChecks> {
    dir: InstallDir,
    transport: T,
    checker: C,
    host: Host,
}

impl<T: Transport> Installer<T, BuiltinChecks> {
    /// An installer into `dir` that downloads with `transport`, resolves
    /// against `host` and checks with the built-in checks.
    pub fn new(dir: impl Into<InstallDir>, transport: T, host: Host) -> Self {
        Installer {
            dir: dir.into(),
            transport,
            checker: BuiltinChecks,
            host,
        }
    }
}

impl<T: Transport, C: ArtifactChecker> Installer<T, C> {
    /// Check artifacts with `checker` instead (the WASM sandbox, say).
    pub fn checker<D: ArtifactChecker>(self, checker: D) -> Installer<T, D> {
        Installer {
            dir: self.dir,
            transport: self.transport,
            checker,
            host: self.host,
        }
    }

    /// The install directory.
    pub fn dir(&self) -> &InstallDir {
        &self.dir
    }

    /// The host it resolves against.
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Install `version`, a version of a listing read through `index`.
    ///
    /// Nothing is written until every check has passed: the kind installs,
    /// the listing was read through `index`, the index has not expired and
    /// names the listing, the version is not yanked and suits the host, the
    /// URL is HTTPS, the download is at most and exactly the declared size
    /// and has the listed SHA-256, and the artifact passes its check by
    /// kind. Then the file is moved into place atomically (always inside
    /// the install directory, at `<id>/<id>-<version>.<extension>`), the
    /// lockfile is written, and an older version's file is removed.
    ///
    /// # Security
    ///
    /// `now` is the caller's clock, for the index's expiry; a host passes
    /// `SystemTime::now()`. Neither the transport nor the checker can make
    /// it install bytes other than the listed size and SHA-256.
    ///
    /// ```
    /// # let read = |name: &str| {
    /// #     std::fs::read(format!("{}/tests/formats/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    /// # };
    /// # use std::time::{Duration, UNIX_EPOCH};
    /// # use rich_marketplace::{verify_index, KeySet};
    /// # let keys = KeySet::from_json(&read("keys/keys-1.json")).unwrap();
    /// # let signature = String::from_utf8(read("index.json.minisig")).unwrap();
    /// # let now = UNIX_EPOCH + Duration::from_secs(1_792_540_800);
    /// # let index = verify_index(&keys, &read("index.json"), &signature, None, now).unwrap();
    /// # let dir = std::env::temp_dir().join(format!("rich-marketplace-doc-install-{}", std::process::id()));
    /// use rich_marketplace::semver::Version;
    /// use rich_marketplace::{resolve, Host, InstallError, Installer, MemoryTransport, Request};
    ///
    /// let listing = index.read_listing("solarized", &read("packages/solarized.json")).unwrap();
    /// let host = Host::new(Version::new(0, 1, 0), (1, 0), ["transform"]);
    /// let version = resolve(&listing, &host, &Request::Newest).unwrap();
    /// let url = version.artifact().url();
    ///
    /// // Bytes other than the listed ones are refused, and nothing is written.
    /// let other = b"[styles]\nwarning = bold tan\ninfo = dim cyan\n";
    /// let installer = Installer::new(&dir, MemoryTransport::new().with(url, other.to_vec()), host.clone());
    /// assert!(matches!(installer.install(&index, version, now), Err(InstallError::HashMismatch { .. })));
    ///
    /// let theme = b"[styles]\nwarning = bold red\ninfo = dim cyan\n";
    /// let installer = Installer::new(&dir, MemoryTransport::new().with(url, theme.to_vec()), host);
    /// let entry = installer.install(&index, version, now)?;
    /// assert_eq!(entry.path(), "solarized/solarized-1.2.0.ini");
    /// assert_eq!(installer.dir().load("solarized").unwrap(), theme);
    /// # std::fs::remove_dir_all(&dir).unwrap();
    /// # Ok::<(), InstallError>(())
    /// ```
    pub fn install(
        &self,
        index: &VerifiedIndex,
        version: VerifiedVersion<'_>,
        now: SystemTime,
    ) -> Result<LockEntry, InstallError> {
        let listing = version.listing();
        let id = listing.id();
        if !listing.kind().is_installable() {
            return Err(InstallError::NotInstallable {
                id: id.to_string(),
                kind: listing.kind(),
            });
        }
        // Where it goes, worked out before anything else is looked at.
        let number = version.version().to_string();
        let relative = install_path(id, &number, version.artifact().url())?;
        if listing.index_serial() != index.serial() || listing.index_sha256() != index.sha256() {
            return Err(InstallError::OtherIndex {
                id: id.to_string(),
                listing_serial: listing.index_serial(),
                index_serial: index.serial(),
            });
        }
        index.check_fresh(now)?;
        if index.entry(id).is_none() {
            return Err(ListingError::NotInIndex(id.to_string()).into());
        }
        if let Some(reason) = version.yanked() {
            return Err(ResolveError::Yanked {
                id: id.to_string(),
                version: version.version().to_string(),
                reason: reason.to_string(),
            }
            .into());
        }
        self.host
            .check(listing.kind(), &version)
            .map_err(|reason| ResolveError::Incompatible {
                id: id.to_string(),
                version: version.version().to_string(),
                reason,
            })?;
        let artifact = version.artifact();
        require_https(artifact.url())?;
        let bytes = self.transport.get(artifact.url(), artifact.size())?;
        if bytes.len() as u64 != artifact.size() {
            return Err(InstallError::SizeMismatch {
                expected: artifact.size(),
                actual: bytes.len() as u64,
            });
        }
        let actual = sha256_hex(&bytes);
        if actual != artifact.sha256() {
            return Err(InstallError::HashMismatch {
                expected: artifact.sha256().to_string(),
                actual,
            });
        }
        match (listing.kind(), version.requires()) {
            (Kind::WasmPlugin, &Requires::Abi { major, minor }) => {
                let expected = WasmExpectation {
                    id,
                    version: &number,
                    abi: (major, minor),
                    capabilities: version.capabilities(),
                };
                self.checker.check_wasm(&bytes, &expected)?;
            }
            (Kind::MicroPack, _) => self.checker.check_micro_pack(&bytes, id, &number)?,
            (Kind::Theme, _) => self.checker.check_theme(&bytes)?,
            _ => {}
        }

        // Read the lockfile first, so a broken one stops the install
        // before anything is written.
        let mut lockfile = self.dir.lockfile()?;
        let destination = self.dir.root.join(&relative);
        write_atomically(&destination, &bytes).map_err(|e| LockfileError::Io {
            path: destination.clone(),
            source: std::sync::Arc::new(e),
        })?;
        let entry = LockEntry {
            id: id.to_string(),
            kind: listing.kind(),
            version: version.version().clone(),
            tier: listing.tier(),
            url: artifact.url().to_string(),
            sha256: artifact.sha256().to_string(),
            size: artifact.size(),
            index_serial: index.serial(),
            path: relative,
            extra: serde_json::Map::new(),
        };
        let previous = lockfile.insert(entry.clone());
        lockfile.save(&self.dir.lockfile_path())?;
        if let Some(previous) = previous
            && previous.path != entry.path
        {
            let _ = fs::remove_file(previous.file(&self.dir.root));
        }
        Ok(entry)
    }
}

/// The files the install directory holds beside its packages, the last one
/// `rich plugin`'s own: a package of that name would take its place.
/// `scripts/validate_marketplace.py` refuses the same ids in a listing.
const RESERVED_IDS: [&str; 3] = [
    crate::lockfile::LOCKFILE_NAME,
    crate::agents::AGENTS_FILE_NAME,
    "marketplace.state.json",
];

/// Where `id`'s `version` is installed, relative to the install directory:
/// `<id>/<id>-<version>.<extension>`. The id is checked against the name
/// rule here too, whatever checked it before, so the path is always two
/// plain components under the directory, and never one of the files kept
/// beside the packages.
fn install_path(id: &str, version: &str, url: &str) -> Result<String, InstallError> {
    let unsafe_id = || {
        InstallError::Listing(ListingError::Invalid {
            at: "id".into(),
            message: "not a valid package id".into(),
        })
    };
    if !is_valid_name(id) || id.starts_with('.') || RESERVED_IDS.contains(&id.trim_end_matches('.'))
    {
        return Err(unsafe_id());
    }
    let version_ok = !version.is_empty()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'));
    let relative = format!("{id}/{id}-{version}.{}", extension(url));
    if !version_ok || !safe_path(id, &relative) {
        return Err(unsafe_id());
    }
    Ok(relative)
}

/// The artifact URL's file extension, which the schema fixes per kind.
fn extension(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit_once('.')
        .map(|(_, ext)| ext)
        .filter(|ext| !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("bin")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::VerifiedListing;
    use crate::listing::{Artifact, ListedVersion, Listing, Tier};
    use crate::transport::MemoryTransport;

    #[test]
    fn install_paths_are_two_plain_components() {
        let url = "https://example.test/x.wasm";
        assert_eq!(
            install_path("shout", "0.2.0", url).unwrap(),
            "shout/shout-0.2.0.wasm"
        );
        assert_eq!(
            install_path("a.b-c", "1.0.0-rc.1+build.5", "https://e.test/f?x.y").unwrap(),
            "a.b-c/a.b-c-1.0.0-rc.1+build.5.bin"
        );
        for id in [
            "..",
            "../escape",
            "a/../../b",
            "/etc",
            ".hidden",
            "a\\b",
            "",
            "A",
        ] {
            assert!(install_path(id, "0.2.0", url).is_err(), "{id:?}");
        }
        // The names of the files kept beside the packages; Windows drops
        // a name's trailing dots.
        for id in [
            "marketplace.lock.json",
            "marketplace.state.json",
            "agents.json",
            "agents.json.",
        ] {
            assert!(install_path(id, "0.2.0", url).is_err(), "{id:?}");
        }
        assert!(install_path("agents.json5", "0.2.0", url).is_ok());
        for version in ["", "1/../../x", "1\\x"] {
            assert!(install_path("shout", version, url).is_err(), "{version:?}");
        }
    }

    /// Whatever made a listing, its id never takes a file outside the
    /// install directory: the id is checked again when the path is made.
    #[test]
    fn a_hostile_id_writes_nothing_outside_the_install_directory() {
        let base = std::env::temp_dir().join(format!("rs-rich-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("plugins");
        fs::create_dir_all(&root).unwrap();
        let body = b"[styles]\nwarning = bold red\n".to_vec();
        let url = "https://example.test/escape.ini";
        for id in [
            "../escape",
            "..",
            "../../escape",
            "/tmp/escape",
            "a/../../escape",
        ] {
            let listing = Listing {
                schema_version: 1,
                id: id.to_string(),
                kind: Kind::Theme,
                name: "Escape".into(),
                description: "d".into(),
                tier: Tier::Community,
                license: "MIT".into(),
                authors: Vec::new(),
                repository: "https://example.test/r".into(),
                homepage: None,
                keywords: Vec::new(),
                crate_info: None,
                agent: None,
                recommended: None,
                versions: vec![ListedVersion {
                    version: semver::Version::new(1, 0, 0),
                    published: "2026-10-01".into(),
                    requires: Requires::ThemeFormat(1),
                    artifact: Artifact {
                        url: url.into(),
                        sha256: sha256_hex(&body),
                        size: body.len() as u64,
                    },
                    source_revision: None,
                    capabilities: Vec::new(),
                    permissions: Vec::new(),
                    yanked: None,
                }],
            };
            let index = VerifiedIndex::for_tests(7, [id]);
            let verified = VerifiedListing::for_tests(listing, &index);
            let version = verified.verified_versions().next().unwrap();
            let host = Host::new(semver::Version::new(0, 1, 0), (1, 0), ["transform"]);
            let transport = MemoryTransport::new().with(url, body.clone());
            let error = Installer::new(&root, transport, host)
                .install(&index, version, std::time::UNIX_EPOCH)
                .unwrap_err();
            assert!(
                matches!(&error, InstallError::Listing(ListingError::Invalid { at, .. }) if at == "id"),
                "{id}: {error}"
            );
        }
        // Nothing was written anywhere: not beside the install directory,
        // and not in it.
        let mut written: Vec<_> = fs::read_dir(&base)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        written.sort();
        assert_eq!(written, ["plugins"]);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_install_directory_follows_the_environment() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| std::ffi::OsString::from(v))
            }
        };
        let dir = |pairs| InstallDir::from_vars(vars(pairs)).map(|d| d.root().to_path_buf());
        assert_eq!(
            dir(&[("RICH_PLUGIN_DIR", "/p"), ("HOME", "/h")]),
            Some(PathBuf::from("/p"))
        );
        assert_eq!(
            dir(&[("RICH_PLUGIN_DIR", ""), ("HOME", "/h")]),
            Some(PathBuf::from("/h/.local/share/rich/plugins"))
        );
        if !cfg!(windows) {
            assert_eq!(
                dir(&[("XDG_DATA_HOME", "/d"), ("HOME", "/h")]),
                Some(PathBuf::from("/d/rich/plugins"))
            );
            // A relative XDG_DATA_HOME is ignored, as the spec says.
            assert_eq!(
                dir(&[("XDG_DATA_HOME", "d"), ("HOME", "/h")]),
                Some(PathBuf::from("/h/.local/share/rich/plugins"))
            );
        }
        assert_eq!(dir(&[]), None);
    }
}
