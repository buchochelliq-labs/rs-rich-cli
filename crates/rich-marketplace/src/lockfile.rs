//! The lockfile: what is installed, from where, and what it hashes to.
//!
//! It is written only after a verified install ([`Installer::install`]) or
//! a removal ([`InstallDir::remove`]): the write side is not public. So
//! loading checks each file against it and nothing else: no network, and
//! an expired or unverifiable index never stops an installed package from
//! loading.
//!
//! There is no lock between processes: two installs into one directory at
//! once can each read the lockfile before the other writes it, and the
//! second write then loses the first's entry (its file stays, unrecorded,
//! and is never loaded). Each write is atomic, so the lockfile is never
//! half-written. Run one `rich plugin` at a time per install directory.
//!
//! [`Installer::install`]: crate::Installer::install
//! [`InstallDir::remove`]: crate::InstallDir::remove
//!
//! ```json
//! {
//!   "schema_version": 1,
//!   "packages": {
//!     "shout": {
//!       "kind": "wasm-plugin", "version": "0.2.0", "tier": "community",
//!       "url": "https://…/shout.wasm", "sha256": "…", "size": 2048,
//!       "index_serial": 42, "path": "shout/shout-0.2.0.wasm"
//!     }
//!   }
//! }
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::error::LockfileError;
use crate::listing::{Kind, Tier};
use crate::util::{is_lower_hex, is_valid_name, parse_json, sha256_hex};

/// The only lockfile format this release reads.
pub const LOCKFILE_SCHEMA_VERSION: u64 = 1;

/// The keys of a lockfile entry this release reads.
const KNOWN_KEYS: [&str; 8] = [
    "kind",
    "version",
    "tier",
    "url",
    "sha256",
    "size",
    "index_serial",
    "path",
];

/// The lockfile's name in the install directory.
pub const LOCKFILE_NAME: &str = "marketplace.lock.json";

/// One installed package, as the lockfile records it. Only an install
/// makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockEntry {
    pub(crate) id: String,
    pub(crate) kind: Kind,
    pub(crate) version: semver::Version,
    pub(crate) tier: Tier,
    pub(crate) url: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    pub(crate) index_serial: u64,
    pub(crate) path: String,
    /// Keys this release does not know, as read, written back unchanged.
    pub(crate) extra: Map<String, Value>,
}

impl LockEntry {
    /// The package id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What kind of package it is.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The version installed.
    pub fn version(&self) -> &semver::Version {
        &self.version
    }

    /// Its tier when it was installed.
    pub fn tier(&self) -> Tier {
        self.tier
    }

    /// Where it was downloaded from.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The lowercase hex SHA-256 of the installed file.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Its size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The serial of the index it was installed from.
    pub fn index_serial(&self) -> u64 {
        self.index_serial
    }

    /// The file, relative to the install directory (`<id>/<file>`).
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The installed file's absolute path under `root`.
    pub fn file(&self, root: &Path) -> PathBuf {
        root.join(&self.path)
    }

    /// Read the installed file and check it against this entry. The bytes
    /// returned are the ones checked: load those, not the file again.
    pub fn verify(&self, root: &Path) -> Result<Vec<u8>, LockfileError> {
        let path = self.file(root);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(LockfileError::Missing {
                    id: self.id.clone(),
                    path,
                });
            }
            Err(e) => return Err(io_error(&path, e)),
        };
        let actual = sha256_hex(&bytes);
        if actual != self.sha256 || bytes.len() as u64 != self.size {
            return Err(LockfileError::Mismatch {
                id: self.id.clone(),
                expected: self.sha256.clone(),
                actual,
            });
        }
        Ok(bytes)
    }
}

/// Every installed package, by id.
///
/// What a newer release wrote is kept: an entry of a kind or tier this
/// release does not know is skipped on load (see [`skipped`](Self::skipped))
/// but written back as it was, and so are keys this release does not know,
/// in an entry or at the top. An unsafe `path`, a malformed `sha256` or an
/// invalid id refuses the whole file, whatever the entry's kind.
///
/// It is read here; only an install or a removal writes it.
///
/// ```
/// # let read = |name: &str| {
/// #     std::fs::read(format!("{}/tests/formats/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
/// # };
/// use rich_marketplace::semver::Version;
/// use rich_marketplace::{Kind, Lockfile};
///
/// let text = read("marketplace.lock.json");
/// let lock = Lockfile::parse(&text)?;
/// let shout = lock.get("shout").unwrap();
/// assert_eq!(shout.kind(), Kind::WasmPlugin);
/// assert_eq!(shout.version(), &Version::new(0, 2, 0));
/// assert_eq!(shout.path(), "shout/shout-0.2.0.wasm");
/// // Written back as it was read.
/// assert_eq!(lock.to_json().as_bytes(), text);
/// # Ok::<(), rich_marketplace::LockfileError>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lockfile {
    entries: BTreeMap<String, LockEntry>,
    /// Entries of a kind or tier this release does not know, as read.
    skipped: BTreeMap<String, Map<String, Value>>,
    /// Top-level keys this release does not know, as read.
    extra: Map<String, Value>,
}

fn io_error(path: &Path, error: std::io::Error) -> LockfileError {
    LockfileError::Io {
        path: path.to_path_buf(),
        source: std::sync::Arc::new(error),
    }
}

/// `<id>/<file>`: two plain components, the first the id.
pub(crate) fn safe_path(id: &str, path: &str) -> bool {
    let components: Vec<_> = Path::new(path).components().collect();
    components.len() == 2
        && components[0] == Component::Normal(id.as_ref())
        && matches!(components[1], Component::Normal(_))
        && !path.contains('\\')
}

impl Lockfile {
    /// An empty lockfile.
    pub(crate) fn new() -> Self {
        Lockfile::default()
    }

    /// Read the lockfile at `path`; a missing file is an empty lockfile.
    pub fn load(path: &Path) -> Result<Self, LockfileError> {
        match fs::read(path) {
            Ok(bytes) => Lockfile::parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Lockfile::new()),
            Err(e) => Err(io_error(path, e)),
        }
    }

    /// Read a lockfile's bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self, LockfileError> {
        let invalid = |message: String| LockfileError::Invalid(message);
        let value = parse_json(bytes).map_err(|e| invalid(e.message))?;
        let Value::Object(mut top) = value else {
            return Err(invalid("not a JSON object".into()));
        };
        match top
            .remove("schema_version")
            .as_ref()
            .and_then(Value::as_u64)
        {
            Some(LOCKFILE_SCHEMA_VERSION) => {}
            Some(other) => return Err(LockfileError::UnsupportedSchema(other)),
            None => return Err(invalid("schema_version: missing".into())),
        }
        let Some(Value::Object(packages)) = top.remove("packages") else {
            return Err(invalid("packages: missing or not an object".into()));
        };
        let mut lockfile = Lockfile {
            extra: top,
            ..Lockfile::default()
        };
        for (id, entry) in packages {
            let Value::Object(mut entry) = entry else {
                return Err(invalid(format!("packages.{id}: not an object")));
            };
            if !is_valid_name(&id) {
                return Err(invalid(format!("packages.{id}: not a valid package id")));
            }
            let text = |entry: &Map<String, Value>, key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| invalid(format!("packages.{id}.{key}: missing or not a string")))
            };
            // Whatever the kind: the file stays in its folder and its hash
            // is one.
            let sha256 = text(&entry, "sha256")?;
            if !is_lower_hex(&sha256, 64) {
                return Err(invalid(format!("packages.{id}.sha256: not a SHA-256")));
            }
            let path = text(&entry, "path")?;
            if !safe_path(&id, &path) {
                return Err(invalid(format!("packages.{id}.path: must be {id}/<file>")));
            }
            let kind = Kind::parse(&text(&entry, "kind")?);
            let tier = Tier::parse(&text(&entry, "tier")?);
            let (Some(kind), Some(tier)) = (kind, tier) else {
                // A newer release's kind or tier: kept as it is.
                lockfile.skipped.insert(id, entry);
                continue;
            };
            let number = |entry: &Map<String, Value>, key: &str| {
                entry.get(key).and_then(Value::as_u64).ok_or_else(|| {
                    invalid(format!("packages.{id}.{key}: missing or not an integer"))
                })
            };
            let version = semver::Version::parse(&text(&entry, "version")?)
                .map_err(|e| invalid(format!("packages.{id}.version: not a version: {e}")))?;
            let parsed = LockEntry {
                id: id.clone(),
                kind,
                version,
                tier,
                url: text(&entry, "url")?,
                sha256,
                size: number(&entry, "size")?,
                index_serial: number(&entry, "index_serial")?,
                path,
                extra: Map::new(),
            };
            for key in KNOWN_KEYS {
                entry.remove(key);
            }
            lockfile.entries.insert(
                id,
                LockEntry {
                    extra: entry,
                    ..parsed
                },
            );
        }
        Ok(lockfile)
    }

    /// The lockfile as JSON: every entry and key it was read with, those
    /// this release skipped included.
    pub fn to_json(&self) -> String {
        // By id; in an entry, the keys this release knows, then the rest.
        let mut packages = BTreeMap::new();
        for (id, entry) in &self.skipped {
            packages.insert(id, Value::Object(entry.clone()));
        }
        for (id, e) in &self.entries {
            let mut entry = Map::new();
            for (key, value) in [
                ("kind", json!(e.kind.as_str())),
                ("version", json!(e.version.to_string())),
                ("tier", json!(e.tier.as_str())),
                ("url", json!(e.url)),
                ("sha256", json!(e.sha256)),
                ("size", json!(e.size)),
                ("index_serial", json!(e.index_serial)),
                ("path", json!(e.path)),
            ] {
                entry.insert(key.into(), value);
            }
            entry.extend(e.extra.clone());
            packages.insert(id, Value::Object(entry));
        }
        let packages: Map<String, Value> = packages
            .into_iter()
            .map(|(id, entry)| (id.clone(), entry))
            .collect();
        let mut value = Map::new();
        value.insert("schema_version".into(), json!(LOCKFILE_SCHEMA_VERSION));
        value.insert("packages".into(), Value::Object(packages));
        value.extend(self.extra.clone());
        let mut text = serde_json::to_string_pretty(&Value::Object(value)).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Write the lockfile to `path` atomically (a temporary file beside it,
    /// then a rename).
    pub(crate) fn save(&self, path: &Path) -> Result<(), LockfileError> {
        write_atomically(path, self.to_json().as_bytes()).map_err(|e| io_error(path, e))
    }

    /// The ids of the entries skipped on load because their kind or tier
    /// is one this release does not know (a newer release installed them).
    /// They are not loaded, and are written back unchanged.
    pub fn skipped(&self) -> impl Iterator<Item = &str> {
        self.skipped.keys().map(String::as_str)
    }

    /// One package.
    pub fn get(&self, id: &str) -> Option<&LockEntry> {
        self.entries.get(id)
    }

    /// Every package, by id.
    pub fn entries(&self) -> impl Iterator<Item = &LockEntry> {
        self.entries.values()
    }

    /// Record a package, replacing any earlier entry for its id.
    pub(crate) fn insert(&mut self, entry: LockEntry) -> Option<LockEntry> {
        self.skipped.remove(&entry.id);
        self.entries.insert(entry.id.clone(), entry)
    }

    /// Forget a package.
    pub fn remove(&mut self, id: &str) -> Option<LockEntry> {
        self.entries.remove(id)
    }

    /// Read package `id`'s installed file under `root`, checked against its
    /// entry: what a host does on every load.
    pub fn verify(&self, root: &Path, id: &str) -> Result<Vec<u8>, LockfileError> {
        self.get(id)
            .ok_or_else(|| LockfileError::NotInstalled(id.to_string()))?
            .verify(root)
    }

    /// Check every installed file under `root`.
    pub fn verify_all(&self, root: &Path) -> Vec<(String, Result<(), LockfileError>)> {
        self.entries()
            .map(|e| (e.id.clone(), e.verify(root).map(|_| ())))
            .collect()
    }
}

/// Create `dir` and any missing parents, each private on Unix (mode 700:
/// read, write and search for the owner only), so another local user can
/// neither read nor change what the install directory trusts. A directory
/// that already exists keeps its mode. Elsewhere, `create_dir_all`.
pub fn create_private_dir_all(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Write `bytes` to `path` through a temporary file in the same directory,
/// synced, then renamed over it. The directory is made with
/// [`create_private_dir_all`].
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    create_private_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // The process id and a per-process count, so two writers in one
    // process (two installers, say) never share a temporary file.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = dir.join(format!(".{name}.{}.{count}.partial", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn directories_it_makes_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("rs-rich-lockfile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let file = root.join("plugins/shout/shout-0.2.0.wasm");
        write_atomically(&file, b"x").unwrap();
        for dir in [
            root.clone(),
            root.join("plugins"),
            root.join("plugins/shout"),
        ] {
            let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", dir.display());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn paths_stay_inside_their_package_folder() {
        assert!(safe_path("shout", "shout/shout-0.2.0.wasm"));
        assert!(!safe_path("shout", "other/shout-0.2.0.wasm"));
        assert!(!safe_path("shout", "shout/../x"));
        assert!(!safe_path("shout", "/etc/passwd"));
        assert!(!safe_path("shout", "shout/a/b"));
        assert!(!safe_path("shout", "shout\\..\\x"));
    }

    #[test]
    fn round_trip() {
        let mut lock = Lockfile::new();
        lock.insert(LockEntry {
            id: "shout".into(),
            kind: Kind::WasmPlugin,
            version: semver::Version::new(0, 2, 0),
            tier: Tier::Community,
            url: "https://example.test/shout.wasm".into(),
            sha256: "0".repeat(64),
            size: 8,
            index_serial: 7,
            path: "shout/shout-0.2.0.wasm".into(),
            extra: Map::new(),
        });
        assert_eq!(Lockfile::parse(lock.to_json().as_bytes()).unwrap(), lock);
        let v2 = lock
            .to_json()
            .replace("\"schema_version\": 1", "\"schema_version\": 2");
        assert!(matches!(
            Lockfile::parse(v2.as_bytes()),
            Err(LockfileError::UnsupportedSchema(2))
        ));
    }

    /// What a newer release wrote survives an older one's rewrite: unknown
    /// keys in an entry and at the top, and whole entries of a kind or tier
    /// it does not know, which are skipped on load.
    #[test]
    fn a_newer_releases_entries_and_keys_are_kept() {
        let text = r#"{
  "schema_version": 1,
  "packages": {
    "shout": {
      "kind": "wasm-plugin", "version": "0.2.0", "tier": "community",
      "url": "https://example.test/shout.wasm", "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
      "size": 8, "index_serial": 7, "path": "shout/shout-0.2.0.wasm", "signed_by": "ABCD"
    },
    "glyphs": {
      "kind": "font", "version": "1.0.0", "tier": "community",
      "url": "https://example.test/glyphs.ttf", "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
      "size": 9, "index_serial": 7, "path": "glyphs/glyphs-1.0.0.ttf"
    },
    "gold": {
      "kind": "theme", "version": "1.0.0", "tier": "gold",
      "url": "https://example.test/gold.ini", "sha256": "2222222222222222222222222222222222222222222222222222222222222222",
      "size": 9, "index_serial": 7, "path": "gold/gold-1.0.0.ini"
    }
  },
  "written_by": "rs-rich 9.0"
}"#;
        let lock = Lockfile::parse(text.as_bytes()).unwrap();
        assert_eq!(
            lock.entries().map(LockEntry::id).collect::<Vec<_>>(),
            ["shout"]
        );
        assert_eq!(lock.skipped().collect::<Vec<_>>(), ["glyphs", "gold"]);
        assert!(matches!(
            lock.verify(Path::new("/nowhere"), "glyphs"),
            Err(LockfileError::NotInstalled(_))
        ));
        // Written back, nothing is lost; read again, nothing changed.
        let written = lock.to_json();
        let again: Value = serde_json::from_str(&written).unwrap();
        let original: Value = serde_json::from_str(text).unwrap();
        assert_eq!(again, original);
        assert_eq!(Lockfile::parse(written.as_bytes()).unwrap(), lock);
        // Installing a skipped id replaces its old entry.
        let mut lock = lock;
        let mut entry = lock.get("shout").unwrap().clone();
        entry.id = "gold".into();
        entry.path = "gold/gold-2.0.0.wasm".into();
        lock.insert(entry);
        assert_eq!(lock.skipped().collect::<Vec<_>>(), ["glyphs"]);

        // An unsafe path or a bad hash still refuses the file, whatever the
        // entry's kind.
        for (from, to) in [
            ("glyphs/glyphs-1.0.0.ttf", "../glyphs.ttf"),
            (
                "1111111111111111111111111111111111111111111111111111111111111111",
                "x",
            ),
            ("\"glyphs\": {", "\"../glyphs\": {"),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            assert!(
                matches!(
                    Lockfile::parse(changed.as_bytes()),
                    Err(LockfileError::Invalid(_))
                ),
                "{to}"
            );
        }
    }

    #[test]
    fn temporary_files_are_never_shared() {
        let root =
            std::env::temp_dir().join(format!("rs-rich-lockfile-tmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let path = root.join("lock.json");
                std::thread::spawn(move || write_atomically(&path, format!("{i}").as_bytes()))
            })
            .collect();
        for thread in threads {
            thread.join().unwrap().unwrap();
        }
        let names: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["lock.json"]);
        fs::remove_dir_all(&root).unwrap();
    }
}
