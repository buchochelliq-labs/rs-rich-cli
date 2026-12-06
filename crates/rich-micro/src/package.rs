//! `.richmicro` packages and packs (#580), read-only.
//!
//! A **package** is one asset: a zip archive or a directory holding a
//! `manifest.json` (`schema_version: 1`), a static image, and optionally an
//! animation (GIF, APNG or WebP) and a frame sequence:
//!
//! ```json
//! {
//!   "schema_version": 1,
//!   "name": "status/success",
//!   "alt": "green check mark",
//!   "size": "2x1",
//!   "fallback": { "emoji": "✅", "text": "OK" },
//!   "static": "static.png",
//!   "animation": "animation.gif",
//!   "aliases": ["ok"],
//!   "version": "1.0.0",
//!   "license": "CC0-1.0",
//!   "author": "rs-rich contributors"
//! }
//! ```
//!
//! A **pack** is a directory or zip archive with a `pack.json` listing its
//! packages (folders or, in a pack directory, `.richmicro` archives):
//!
//! ```json
//! { "schema_version": 1, "name": "status", "version": "1.0.0",
//!   "packages": ["success", "warning.richmicro"] }
//! ```
//!
//! The format, and what 1.x promises about it, is written down in
//! [`docs/formats/richmicro.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/formats/richmicro.md).
//! In short: a reader reads the schemas in [`SCHEMA_VERSIONS`]; within a
//! schema it ignores keys it does not know (and reports them:
//! [`MicroAsset::ignored_keys`](crate::MicroAsset::ignored_keys),
//! [`Pack::ignored_keys`]), and refuses only the one package whose known key
//! holds a value it does not know ([`MicroError::NeedsNewerReader`]).
//! `frames` gives its still images no times: see the format page.
//!
//! Everything is untrusted input. Hard [`PackageLimits`] bound the archive, every
//! file, the manifest, the entry count, pixel dimensions, frame counts and
//! the bytes an asset takes decoded; images are checked by their headers,
//! never decoded here. Paths must stay inside the package: absolute paths,
//! `..`, backslashes, and symbolic links (in an archive, any; in a
//! directory, any that leads out of it) are refused.

use std::cell::Cell;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::error::{LimitKind, ManifestProblem, MicroError, UnsafePathReason};
use crate::image::{check_header, sniff};
use crate::limits::PackageLimits;
use crate::model::{
    AssetKind, CellSize, ImageRef, Layer, MAX_COLS, MAX_ROWS, MicroAsset, Origin, PackageLocation,
    Variants,
};
use crate::name::check_name;

/// The manifest's file name.
pub const MANIFEST: &str = "manifest.json";
/// A pack's index file name.
pub const PACK_INDEX: &str = "pack.json";
/// The schema [`create`](crate::create) writes: the lowest that expresses
/// a package. Within a schema, a newer writer only adds optional keys,
/// which a reader of that schema ignores (and reports).
pub const SCHEMA_VERSION: u64 = 1;

/// The `schema_version`s this release reads, for `manifest.json` and
/// `pack.json` alike (one shared number). A package or pack outside it is
/// refused with [`MicroError::UnsupportedSchema`]. A 1.x reader reads
/// schema 1 for the life of the major; schema 2 exists only for a change an
/// older reader must not ignore.
pub const SCHEMA_VERSIONS: std::ops::RangeInclusive<u64> = 1..=1;

/// Whether this release reads `schema_version` `version`.
pub fn reads_schema(version: u64) -> bool {
    SCHEMA_VERSIONS.contains(&version)
}

/// A loaded pack: its assets, and the packages in it that failed, each with
/// its reason. One bad package does not reject the pack.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Pack {
    /// The pack's name.
    pub name: String,
    /// Its version, if it states one.
    pub version: Option<String>,
    /// The assets that loaded.
    pub assets: Vec<MicroAsset>,
    /// The packages that were not loaded, and why.
    pub rejected: Vec<RejectedPackage>,
    /// Keys of `pack.json` this release does not know, and ignored: a newer
    /// writer's optional keys, or a typo.
    pub ignored_keys: Vec<String>,
}

/// A package in a pack that was not loaded, and why.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RejectedPackage {
    /// Its path within the pack, as `pack.json` lists it.
    pub path: String,
    /// Why it was rejected.
    pub error: MicroError,
}

/// What a path held: one package or a pack.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Loaded {
    /// A single package's asset.
    Package(Box<MicroAsset>),
    /// A pack of packages.
    Pack(Pack),
}

/// Check a path from a manifest or an archive: relative, `/`-separated, no
/// empty, `.` or `..` segments, no backslashes, drive letters, NULs or other
/// control characters.
/// Returns it normalised (without a trailing `/`).
pub(crate) fn safe_relative(path: &str) -> Result<String, MicroError> {
    let unsafe_path = |reason| MicroError::unsafe_path(path, reason);
    if path.is_empty() {
        return Err(unsafe_path(UnsafePathReason::Empty));
    }
    if path.starts_with('/') {
        return Err(unsafe_path(UnsafePathReason::Absolute));
    }
    if path.contains('\\') || path.contains('\0') || path.contains(':') {
        return Err(unsafe_path(UnsafePathReason::ForbiddenCharacter));
    }
    // Paths are quoted in messages and `rich micro show`: no C0 or C1
    // control, DEL or format character (a bidi control) may be in one.
    if crate::text::forbidden(path).is_some() {
        return Err(unsafe_path(UnsafePathReason::ControlCharacter));
    }
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    for segment in trimmed.split('/') {
        match segment {
            "" | "." => return Err(unsafe_path(UnsafePathReason::DotSegment)),
            ".." => return Err(unsafe_path(UnsafePathReason::ParentSegment)),
            _ => {}
        }
    }
    Ok(trimmed.to_string())
}

fn io_error(path: &Path, error: std::io::Error) -> MicroError {
    MicroError::io(path.display(), error)
}

/// An archive's error on `path`, as an I/O error.
fn zip_error(path: impl std::fmt::Display, error: zip::result::ZipError) -> MicroError {
    MicroError::io(path, std::io::Error::other(error))
}

/// A FIFO, socket or device where a package or archive was expected.
fn not_a_file(path: &Path) -> MicroError {
    MicroError::io_other(path.display(), "not a regular file or a directory")
}

/// Open `path` for reading if it is a regular file. On Unix it is opened
/// without blocking (`O_NONBLOCK`), so a FIFO put in its place opens at once
/// instead of waiting for a writer, and what was opened is checked: a FIFO,
/// socket or device is refused before anything is read.
pub(crate) fn open_regular(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// Read at most `limit` bytes; more is an error, whatever a header claimed.
fn read_bounded(
    mut reader: impl Read,
    limit: u64,
    kind: LimitKind,
    what: &str,
) -> Result<Vec<u8>, MicroError> {
    let mut out = Vec::new();
    reader
        .by_ref()
        .take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|e| MicroError::io(what, e))?;
    if out.len() as u64 > limit {
        return Err(MicroError::limit(what, kind, None, limit));
    }
    Ok(out)
}

/// What the packages loaded into one layer have read so far, against
/// [`PackageLimits::max_layer_bytes`]: shared by every source the layer opens.
#[derive(Debug)]
pub(crate) struct LayerBudget {
    used: Cell<u64>,
    max: u64,
}

impl LayerBudget {
    pub(crate) fn new(limits: &PackageLimits) -> std::rc::Rc<LayerBudget> {
        std::rc::Rc::new(LayerBudget {
            used: Cell::new(0),
            max: limits.max_layer_bytes,
        })
    }
}

/// Where files are read from: a directory, or a checked zip archive.
enum Source {
    Directory {
        root: PathBuf,
        canonical: PathBuf,
        /// Bytes read from it so far, against `max_total_bytes`.
        read_total: Cell<u64>,
        budget: std::rc::Rc<LayerBudget>,
    },
    Archive {
        path: PathBuf,
        archive: Box<zip::ZipArchive<File>>,
        read_total: Cell<u64>,
        budget: std::rc::Rc<LayerBudget>,
        /// Every folder an entry is in (`a`, `a/b` for `a/b/c.png`), made
        /// in one pass when the archive is opened.
        folders: std::collections::HashSet<String>,
    },
    /// The compiled-in built-in set ([`crate::builtin`]), under `root`.
    Embedded { root: String },
}

impl Source {
    fn directory(root: &Path, budget: &std::rc::Rc<LayerBudget>) -> Result<Self, MicroError> {
        let canonical = root.canonicalize().map_err(|e| io_error(root, e))?;
        Ok(Source::Directory {
            root: root.to_path_buf(),
            canonical,
            read_total: Cell::new(0),
            budget: std::rc::Rc::clone(budget),
        })
    }

    /// Open an archive and check every entry before reading any: the size,
    /// the count, each name, and no links, encryption or duplicates.
    fn archive(
        path: &Path,
        limits: &PackageLimits,
        budget: &std::rc::Rc<LayerBudget>,
    ) -> Result<Self, MicroError> {
        let metadata = std::fs::metadata(path).map_err(|e| io_error(path, e))?;
        if !metadata.is_file() {
            return Err(not_a_file(path));
        }
        if metadata.len() > limits.max_archive_bytes {
            return Err(MicroError::limit(
                path.display(),
                LimitKind::ArchiveBytes,
                Some(metadata.len()),
                limits.max_archive_bytes,
            ));
        }
        // What was opened is checked, in case the path changed since.
        let file = open_regular(path).map_err(|e| io_error(path, e))?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| zip_error(path.display(), e))?;
        if archive.len() > limits.max_entries {
            return Err(MicroError::limit(
                path.display(),
                LimitKind::Entries,
                Some(archive.len() as u64),
                limits.max_entries as u64,
            ));
        }
        let mut seen = std::collections::HashSet::new();
        let mut folders = std::collections::HashSet::new();
        for index in 0..archive.len() {
            let entry = archive
                .by_index_raw(index)
                .map_err(|e| zip_error(path.display(), e))?;
            let name = entry
                .name()
                .map_err(|e| zip_error(path.display(), e))?
                .into_owned();
            let shown = format!("{}!{name}", path.display());
            let normal = match safe_relative(&name) {
                Ok(normal) => normal,
                Err(MicroError::UnsafePath { reason, .. }) => {
                    return Err(MicroError::unsafe_path(shown, reason));
                }
                Err(other) => return Err(other),
            };
            if entry.is_symlink() {
                return Err(MicroError::unsafe_path(
                    shown,
                    UnsafePathReason::SymbolicLink,
                ));
            }
            if entry.encrypted() {
                return Err(MicroError::manifest(
                    path.display(),
                    ManifestProblem::EncryptedEntry(name),
                ));
            }
            if !entry.is_dir() && entry.size() > limits.max_file_bytes {
                return Err(MicroError::limit(
                    shown,
                    LimitKind::FileBytes,
                    Some(entry.size()),
                    limits.max_file_bytes,
                ));
            }
            let mut parent = normal.as_str();
            if entry.is_dir() {
                folders.insert(normal.clone());
            }
            while let Some((folder, _)) = parent.rsplit_once('/') {
                if !folders.insert(folder.to_string()) {
                    break;
                }
                parent = folder;
            }
            if !seen.insert(normal) {
                return Err(MicroError::manifest(
                    path.display(),
                    ManifestProblem::DuplicateEntry(name),
                ));
            }
        }
        Ok(Source::Archive {
            path: path.to_path_buf(),
            archive: Box::new(archive),
            read_total: Cell::new(0),
            budget: std::rc::Rc::clone(budget),
            folders,
        })
    }

    fn display(&self, relative: &str) -> String {
        match self {
            Source::Directory { root, .. } => root.join(relative).display().to_string(),
            Source::Archive { path, .. } => format!("{}!{relative}", path.display()),
            Source::Embedded { root } => format!("builtin:{}", join(root, relative)),
        }
    }

    fn exists(&mut self, relative: &str) -> bool {
        match self {
            Source::Directory { root, .. } => root.join(relative).is_file(),
            Source::Archive { archive, .. } => archive.index_for_name(relative).is_some(),
            Source::Embedded { root } => crate::builtin::file(&join(root, relative)).is_some(),
        }
    }

    fn is_dir(&mut self, relative: &str) -> bool {
        match self {
            Source::Directory { root, .. } => root.join(relative).is_dir(),
            Source::Archive { folders, .. } => folders.contains(relative),
            Source::Embedded { root } => crate::builtin::is_dir(&join(root, relative)),
        }
    }

    /// Read `relative` (already [`safe_relative`]), at most `limit` bytes.
    fn read(
        &mut self,
        relative: &str,
        limit: u64,
        kind: LimitKind,
        limits: &PackageLimits,
    ) -> Result<Vec<u8>, MicroError> {
        let shown = self.display(relative);
        match self {
            Source::Directory {
                root,
                canonical,
                read_total,
                budget,
            } => {
                let left = within_totals(limit, read_total, budget, limits, &shown)?;
                let path = root.join(relative);
                let resolved = path.canonicalize().map_err(|e| io_error(&path, e))?;
                if !resolved.starts_with(&*canonical) {
                    return Err(MicroError::unsafe_path(shown, UnsafePathReason::LinksOut));
                }
                let metadata = std::fs::metadata(&resolved).map_err(|e| io_error(&path, e))?;
                if !metadata.is_file() {
                    return Err(MicroError::io_other(shown, "not a file"));
                }
                if metadata.len() > limit {
                    return Err(MicroError::limit(shown, kind, Some(metadata.len()), limit));
                }
                let file = open_regular(&resolved).map_err(|e| io_error(&path, e))?;
                // What was opened is checked too: it may have changed since.
                if !file.metadata().is_ok_and(|m| m.len() <= limit) {
                    return Err(MicroError::limit(shown, kind, None, limit));
                }
                if metadata.len() > left {
                    return Err(over_totals(read_total, budget, limits, &shown));
                }
                let bytes = read_bounded(file, left, kind, &shown)?;
                spend(read_total, budget, bytes.len());
                Ok(bytes)
            }
            Source::Archive {
                archive,
                read_total,
                budget,
                ..
            } => {
                let entry = archive
                    .by_name(relative)
                    .map_err(|e| zip_error(&shown, e))?;
                if !entry.is_file() {
                    return Err(MicroError::io_other(shown, "not a file"));
                }
                let left = within_totals(limit, read_total, budget, limits, &shown)?;
                let bytes = read_bounded(entry, left, kind, &shown).map_err(|e| {
                    if limit > left {
                        over_totals(read_total, budget, limits, &shown)
                    } else {
                        e
                    }
                })?;
                spend(read_total, budget, bytes.len());
                Ok(bytes)
            }
            Source::Embedded { root } => {
                let bytes = crate::builtin::file(&join(root, relative)).ok_or_else(|| {
                    MicroError::io(
                        &shown,
                        std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"),
                    )
                })?;
                if bytes.len() as u64 > limit {
                    return Err(MicroError::limit(
                        shown,
                        kind,
                        Some(bytes.len() as u64),
                        limit,
                    ));
                }
                Ok(bytes.to_vec())
            }
        }
    }

    /// The layer budget this source counts against.
    fn budget(&self) -> std::rc::Rc<LayerBudget> {
        match self {
            Source::Directory { budget, .. } | Source::Archive { budget, .. } => {
                std::rc::Rc::clone(budget)
            }
            Source::Embedded { .. } => std::rc::Rc::new(LayerBudget {
                used: Cell::new(0),
                max: u64::MAX,
            }),
        }
    }

    fn location(&self, prefix: &str) -> PackageLocation {
        match self {
            Source::Directory { root, .. } => PackageLocation::Directory(if prefix.is_empty() {
                root.clone()
            } else {
                root.join(prefix)
            }),
            Source::Archive { path, .. } => PackageLocation::Archive {
                path: path.clone(),
                prefix: prefix.to_string(),
            },
            Source::Embedded { root } => PackageLocation::BuiltIn(join(root, prefix)),
        }
    }
}

/// `limit` lowered to what the source's total (`max_total_bytes`) and the
/// layer's (`max_layer_bytes`) still allow; an error when nothing is left.
fn within_totals(
    limit: u64,
    read_total: &Cell<u64>,
    budget: &LayerBudget,
    limits: &PackageLimits,
    shown: &str,
) -> Result<u64, MicroError> {
    let source_left = limits.max_total_bytes.saturating_sub(read_total.get());
    let layer_left = budget.max.saturating_sub(budget.used.get());
    if source_left == 0 || layer_left == 0 {
        return Err(over_totals(read_total, budget, limits, shown));
    }
    Ok(limit.min(source_left).min(layer_left))
}

/// Which total a read went over.
fn over_totals(
    read_total: &Cell<u64>,
    budget: &LayerBudget,
    limits: &PackageLimits,
    shown: &str,
) -> MicroError {
    if budget.max.saturating_sub(budget.used.get())
        < limits.max_total_bytes.saturating_sub(read_total.get())
    {
        MicroError::limit(shown, LimitKind::LayerBytes, None, budget.max)
    } else {
        MicroError::limit(shown, LimitKind::TotalBytes, None, limits.max_total_bytes)
    }
}

fn spend(read_total: &Cell<u64>, budget: &LayerBudget, bytes: usize) {
    read_total.set(read_total.get().saturating_add(bytes as u64));
    budget
        .used
        .set(budget.used.get().saturating_add(bytes as u64));
}

fn join(prefix: &str, relative: &str) -> String {
    if prefix.is_empty() {
        relative.to_string()
    } else {
        format!("{prefix}/{relative}")
    }
}

/// Read one file of a loaded package, under `limits`. Used by
/// [`MicroAsset::read_variant`].
pub(crate) fn read_file(
    location: &PackageLocation,
    relative: &str,
    limits: &PackageLimits,
) -> Result<Vec<u8>, MicroError> {
    let relative = safe_relative(relative)?;
    match location {
        PackageLocation::Directory(root) => Source::directory(root, &LayerBudget::new(limits))?
            .read(
                &relative,
                limits.max_file_bytes,
                LimitKind::FileBytes,
                limits,
            ),
        PackageLocation::Archive { path, prefix } => {
            Source::archive(path, limits, &LayerBudget::new(limits))?.read(
                &join(prefix, &relative),
                limits.max_file_bytes,
                LimitKind::FileBytes,
                limits,
            )
        }
        PackageLocation::BuiltIn(prefix) => Source::Embedded {
            root: prefix.clone(),
        }
        .read(
            &relative,
            limits.max_file_bytes,
            LimitKind::FileBytes,
            limits,
        ),
    }
}

/// Load the compiled-in pack at `root` (`status`) into `layer`.
pub(crate) fn load_embedded_pack(
    root: &str,
    layer: Layer,
    limits: &PackageLimits,
) -> Result<Pack, MicroError> {
    let mut source = Source::Embedded {
        root: root.to_string(),
    };
    read_pack(&mut source, None, layer, limits)
}

fn parse_json(bytes: &[u8], what: &str) -> Result<Map<String, Value>, MicroError> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(MicroError::manifest(what, ManifestProblem::NotAnObject)),
        Err(e) => Err(MicroError::manifest(
            what,
            ManifestProblem::InvalidJson(e.to_string()),
        )),
    }
}

fn check_schema(map: &Map<String, Value>, what: &str) -> Result<(), MicroError> {
    match map.get("schema_version") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(version) if reads_schema(version) => Ok(()),
            Some(version) => Err(MicroError::UnsupportedSchema {
                path: what.to_string(),
                found: version,
                supported: SCHEMA_VERSIONS,
            }),
            None => Err(MicroError::manifest(
                what,
                ManifestProblem::SchemaVersionNotANumber,
            )),
        },
        Some(_) => Err(MicroError::manifest(
            what,
            ManifestProblem::SchemaVersionNotANumber,
        )),
        None => Err(MicroError::manifest(
            what,
            ManifestProblem::MissingSchemaVersion,
        )),
    }
}

/// The keys of `map` not in `known`, prefixed with `prefix`: within a
/// schema they are ignored, so a newer writer's optional keys do not refuse
/// the package, and reported, so a typo is seen.
fn unknown_keys(map: &Map<String, Value>, known: &[&str], prefix: &str) -> Vec<String> {
    map.keys()
        .filter(|key| !known.contains(&key.as_str()))
        .map(|key| format!("{prefix}{key}"))
        .collect()
}

fn wrong_type(what: &str, key: &str, expected: &'static str) -> MicroError {
    MicroError::manifest(
        what,
        ManifestProblem::WrongType {
            key: key.to_string(),
            expected,
        },
    )
}

fn string<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<&'a str>, MicroError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(wrong_type(what, key, "a string")),
    }
}

/// [`string`] for free text shown to people (`version`, `license`,
/// `author`, `description`): no C0 or C1 control or DEL, which a terminal
/// would run rather than show, and no format character (a bidi control, a
/// zero-width space), which would make the text display as other text.
fn plain<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<&'a str>, MicroError> {
    let value = string(map, key, what)?;
    if let Some(c) = value.and_then(crate::text::forbidden) {
        return Err(MicroError::manifest(
            what,
            ManifestProblem::ControlCharacter {
                key: key.to_string(),
                character: c,
            },
        ));
    }
    Ok(value)
}

fn required<'a>(map: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, MicroError> {
    string(map, key, what)?
        .ok_or_else(|| MicroError::manifest(what, ManifestProblem::MissingKey(key.to_string())))
}

fn strings(map: &Map<String, Value>, key: &str, what: &str) -> Result<Vec<String>, MicroError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(s) => Ok(s.clone()),
                _ => Err(wrong_type(what, key, "a list of strings")),
            })
            .collect(),
        Some(_) => Err(wrong_type(what, key, "a list of strings")),
    }
}

/// A size of `cols × rows`, both at least 1, beyond [`MAX_COLS`] ×
/// [`MAX_ROWS`]: well formed, but for a newer reader.
fn newer_size(what: &str, cols: u64, rows: u64) -> Option<MicroError> {
    let beyond = cols > u64::from(MAX_COLS) || rows > u64::from(MAX_ROWS);
    (cols >= 1 && rows >= 1 && beyond).then(|| MicroError::NeedsNewerReader {
        path: what.to_string(),
        key: "size".to_string(),
        value: format!("{cols}x{rows}"),
    })
}

fn size(map: &Map<String, Value>, what: &str) -> Result<CellSize, MicroError> {
    let in_manifest =
        |e: MicroError| MicroError::manifest(what, ManifestProblem::Value(Box::new(e)));
    match map.get("size") {
        None | Some(Value::Null) => Ok(CellSize::default()),
        Some(Value::String(s)) => {
            // `COLSxROWS` with one to three digits each, as the parser reads it.
            let digits = |part: &str| {
                (!part.is_empty() && part.len() <= 3 && part.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| part.parse::<u64>().ok())
                    .flatten()
            };
            if let Some((cols, rows)) = s.split_once(['x', 'X'])
                && let (Some(cols), Some(rows)) = (digits(cols), digits(rows))
                && let Some(newer) = newer_size(what, cols, rows)
            {
                return Err(newer);
            }
            s.parse().map_err(in_manifest)
        }
        Some(Value::Object(size)) => {
            let get = |key: &str| match size.get(key) {
                Some(Value::Number(n)) => n
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or_else(|| {
                        in_manifest(MicroError::InvalidSize(format!(
                            "size.{key} is out of range"
                        )))
                    }),
                None if key == "rows" => Ok(1),
                _ => Err(wrong_type(what, &format!("size.{key}"), "a number")),
            };
            let (cols, rows) = (get("cols")?, get("rows")?);
            if let Some(newer) = newer_size(what, u64::from(cols), u64::from(rows)) {
                return Err(newer);
            }
            CellSize::new(cols, rows).map_err(in_manifest)
        }
        Some(_) => Err(wrong_type(
            what,
            "size",
            "\"COLSxROWS\" or {\"cols\": …, \"rows\": …}",
        )),
    }
}

const MANIFEST_KEYS: &[&str] = &[
    "schema_version",
    "name",
    "kind",
    "size",
    "alt",
    "fallback",
    "static",
    "animation",
    "frames",
    "aliases",
    "version",
    "license",
    "author",
];

/// Read the package at `prefix` in `source`.
fn read_package(
    source: &mut Source,
    prefix: &str,
    origin: Origin,
    limits: &PackageLimits,
) -> Result<MicroAsset, MicroError> {
    let manifest_path = join(prefix, MANIFEST);
    let what = source.display(&manifest_path);
    let bytes = source.read(
        &manifest_path,
        limits.max_manifest_bytes,
        LimitKind::ManifestBytes,
        limits,
    )?;
    let map = parse_json(&bytes, &what)?;
    check_schema(&map, &what)?;
    let mut ignored = unknown_keys(&map, MANIFEST_KEYS, "");

    let name = required(&map, "name", &what)?;
    let alt = required(&map, "alt", &what)?;
    let in_manifest = |e: MicroError| match e {
        MicroError::InvalidName(_) => e,
        MicroError::Manifest { path, problem } if path.is_empty() => {
            MicroError::manifest(&what, problem)
        }
        other => MicroError::manifest(&what, ManifestProblem::Value(Box::new(other))),
    };
    let mut asset = MicroAsset::new(name, alt)
        .map_err(in_manifest)?
        .with_size(size(&map, &what)?)
        .map_err(in_manifest)?;
    match map.get("fallback") {
        None | Some(Value::Null) => {}
        Some(Value::Object(fallback)) => {
            ignored.extend(unknown_keys(fallback, &["emoji", "text"], "fallback."));
            if let Some(emoji) = string(fallback, "emoji", &what)? {
                asset = asset.with_emoji(emoji).map_err(in_manifest)?;
            }
            if let Some(text) = string(fallback, "text", &what)? {
                asset = asset.with_text(text).map_err(in_manifest)?;
            }
        }
        Some(_) => {
            return Err(wrong_type(
                &what,
                "fallback",
                "an object with \"emoji\" and/or \"text\"",
            ));
        }
    }
    for alias in strings(&map, "aliases", &what)? {
        asset = asset.with_alias(&alias).map_err(in_manifest)?;
    }
    if let Some(version) = plain(&map, "version", &what)? {
        asset = asset.with_version(version).map_err(in_manifest)?;
    }
    if let Some(license) = plain(&map, "license", &what)? {
        asset = asset.with_license(license).map_err(in_manifest)?;
    }
    if let Some(author) = plain(&map, "author", &what)? {
        asset = asset.with_author(author).map_err(in_manifest)?;
    }

    // Images: header-checked against the limits, never decoded.
    let mut load = |relative: &str, animation: bool| -> Result<ImageRef, MicroError> {
        let relative = safe_relative(relative)?;
        let full = join(prefix, &relative);
        let bytes = source.read(&full, limits.max_file_bytes, LimitKind::FileBytes, limits)?;
        let shown = source.display(&full);
        let info = sniff(&bytes, limits.max_frames).map_err(|e| MicroError::image(&shown, e))?;
        check_header(&info, animation, limits, &shown)?;
        Ok(ImageRef {
            path: relative,
            info,
            bytes: bytes.len() as u64,
        })
    };
    let static_path = required(&map, "static", &what)?;
    let static_image = load(static_path, false)?;
    let animation = string(&map, "animation", &what)?
        .map(|path| load(path, true))
        .transpose()?;
    let frame_paths = strings(&map, "frames", &what)?;
    if frame_paths.len() as u64 > limits.max_frames as u64 {
        return Err(MicroError::limit(
            &what,
            LimitKind::Frames,
            Some(frame_paths.len() as u64),
            u64::from(limits.max_frames),
        ));
    }
    let frames = frame_paths
        .iter()
        .map(|path| load(path, false))
        .collect::<Result<Vec<_>, _>>()?;
    let variants = Variants {
        static_image: Some(static_image),
        animation,
        frames,
    };
    let total_frames: u64 = variants
        .iter()
        .map(|image| image.info.frames as u64)
        .sum::<u64>()
        - 1;
    if total_frames > limits.max_frames as u64 {
        return Err(MicroError::limit(
            &what,
            LimitKind::Frames,
            Some(total_frames),
            u64::from(limits.max_frames),
        ));
    }
    let decoded: u64 = variants
        .iter()
        .map(|image| image.info.decoded_bytes())
        .sum();
    if decoded > limits.max_decoded_bytes {
        return Err(MicroError::limit(
            &what,
            LimitKind::DecodedBytes,
            Some(decoded),
            limits.max_decoded_bytes,
        ));
    }

    let kind = match string(&map, "kind", &what)? {
        Some(kind) => kind.parse().map_err(|_| MicroError::NeedsNewerReader {
            path: what.clone(),
            key: "kind".to_string(),
            value: kind.to_string(),
        })?,
        None if variants.animation.is_some() || !variants.frames.is_empty() => AssetKind::Animated,
        None => AssetKind::Static,
    };
    let asset = asset
        .with_kind(kind)
        .with_ignored_keys(ignored)
        .with_variants(variants)
        .with_origin(Origin {
            location: Some(source.location(prefix)),
            ..origin
        });
    asset.validate().map_err(in_manifest)?;
    Ok(asset)
}

const PACK_KEYS: &[&str] = &[
    "schema_version",
    "name",
    "version",
    "description",
    "license",
    "author",
    "packages",
];

/// Read the pack whose `pack.json` is at `source`'s root.
fn read_pack(
    source: &mut Source,
    pack_dir: Option<&Path>,
    layer: Layer,
    limits: &PackageLimits,
) -> Result<Pack, MicroError> {
    let what = source.display(PACK_INDEX);
    let bytes = source.read(
        PACK_INDEX,
        limits.max_manifest_bytes,
        LimitKind::ManifestBytes,
        limits,
    )?;
    let map = parse_json(&bytes, &what)?;
    check_schema(&map, &what)?;
    let ignored_keys = unknown_keys(&map, PACK_KEYS, "");
    let name = required(&map, "name", &what)?;
    check_name(name)?;
    for key in ["description", "license", "author"] {
        plain(&map, key, &what)?;
    }
    let packages = strings(&map, "packages", &what)?;
    if packages.len() > limits.max_packages {
        return Err(MicroError::limit(
            &what,
            LimitKind::Packages,
            Some(packages.len() as u64),
            limits.max_packages as u64,
        ));
    }
    let mut pack = Pack {
        name: name.to_string(),
        version: plain(&map, "version", &what)?.map(str::to_string),
        assets: Vec::new(),
        rejected: Vec::new(),
        ignored_keys,
    };
    for package in packages {
        let origin = Origin {
            layer,
            pack: Some(pack.name.clone()),
            location: None,
        };
        let result = safe_relative(&package).and_then(|relative| {
            if source.is_dir(&relative) {
                return read_package(source, &relative, origin, limits);
            }
            // A `.richmicro` archive inside a pack directory. (Inside a pack
            // archive, packages are folders: archives do not nest.)
            match (pack_dir, source.exists(&relative)) {
                (Some(dir), true) => {
                    let path = dir.join(&relative);
                    // `read` checks it does not link out of the pack.
                    let canonical_dir = dir.canonicalize().map_err(|e| io_error(dir, e))?;
                    let resolved = path.canonicalize().map_err(|e| io_error(&path, e))?;
                    if !resolved.starts_with(&canonical_dir) {
                        return Err(MicroError::unsafe_path(
                            path.display(),
                            UnsafePathReason::LinksOut,
                        ));
                    }
                    let mut inner = Source::archive(&path, limits, &source.budget())?;
                    read_package(&mut inner, "", origin, limits)
                }
                _ => Err(MicroError::manifest(
                    source.display(&relative),
                    ManifestProblem::MissingPackage,
                )),
            }
        });
        match result {
            Ok(asset) => pack.assets.push(asset),
            Err(error) => pack.rejected.push(RejectedPackage {
                path: package,
                error,
            }),
        }
    }
    Ok(pack)
}

/// Load a package from a directory or a zip archive.
pub fn load_package(
    path: &Path,
    layer: Layer,
    limits: &PackageLimits,
) -> Result<MicroAsset, MicroError> {
    match load(path, layer, limits)? {
        Loaded::Package(asset) => Ok(*asset),
        Loaded::Pack(_) => Err(MicroError::manifest(
            path.display(),
            ManifestProblem::NotAPackage,
        )),
    }
}

/// Load a pack from a directory or a zip archive.
pub fn load_pack(path: &Path, layer: Layer, limits: &PackageLimits) -> Result<Pack, MicroError> {
    match load(path, layer, limits)? {
        Loaded::Pack(pack) => Ok(pack),
        Loaded::Package(_) => Err(MicroError::manifest(
            path.display(),
            ManifestProblem::NotAPack,
        )),
    }
}

/// Load whatever `path` holds: a package (`manifest.json`) or a pack
/// (`pack.json`), as a directory or a zip archive.
pub fn load(path: &Path, layer: Layer, limits: &PackageLimits) -> Result<Loaded, MicroError> {
    load_in(path, layer, limits, &LayerBudget::new(limits))
}

/// [`load`], counting what it reads against a layer's `budget`.
pub(crate) fn load_in(
    path: &Path,
    layer: Layer,
    limits: &PackageLimits,
    budget: &std::rc::Rc<LayerBudget>,
) -> Result<Loaded, MicroError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| io_error(path, e))?;
    let metadata = if metadata.file_type().is_symlink() {
        std::fs::metadata(path).map_err(|e| io_error(path, e))?
    } else {
        metadata
    };
    let is_dir = metadata.is_dir();
    // Only a regular file is opened as an archive: opening a FIFO blocks
    // until something writes to it, and a device or socket is no archive.
    if !is_dir && !metadata.is_file() {
        return Err(not_a_file(path));
    }
    let mut source = if is_dir {
        Source::directory(path, budget)?
    } else {
        Source::archive(path, limits, budget)?
    };
    let origin = Origin {
        layer,
        pack: None,
        location: None,
    };
    if source.exists(MANIFEST) {
        read_package(&mut source, "", origin, limits).map(|asset| Loaded::Package(Box::new(asset)))
    } else if source.exists(PACK_INDEX) {
        read_pack(&mut source, is_dir.then_some(path), layer, limits).map(Loaded::Pack)
    } else {
        Err(MicroError::manifest(
            path.display(),
            ManifestProblem::NoManifest,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn opening_a_fifo_does_not_wait_for_a_writer() {
        // The check after the open is what refuses it: a FIFO swapped in
        // after any earlier check is opened at once and then refused.
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|status| status.success()) {
            return;
        }
        let error = open_regular(&fifo).unwrap_err();
        assert!(error.to_string().contains("not a regular file"), "{error}");
        std::fs::write(dir.path().join("file"), b"x").unwrap();
        assert!(open_regular(&dir.path().join("file")).is_ok());
    }

    #[test]
    fn relative_paths() {
        assert_eq!(safe_relative("a/b.png").unwrap(), "a/b.png");
        assert_eq!(safe_relative("frames/").unwrap(), "frames");
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a/./b",
            "a//b",
            "C:/x",
            "a\\b",
            "a\0",
            "a\u{1b}]0;title\u{7}",
            "a\u{7f}",
            "a\u{9b}2J",
            "a\u{85}b",
            "a\tb",
        ] {
            assert!(
                matches!(safe_relative(bad), Err(MicroError::UnsafePath { .. })),
                "{bad:?}"
            );
        }
    }
}
