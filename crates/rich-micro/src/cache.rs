//! Decoded, fitted images for drawing, cached (#584).
//!
//! An asset's image is read from its package and checked again as loading
//! checked it, decoded under the package profile of [`PackageLimits`]
//! ([`PackageLimits::decode_limits`]), fitted to exactly its cells at the terminal's cell size, and
//! (for an animation) resampled: deduplicated and rate-limited under a
//! memory budget. The result, a [`Prepared`], is kept in an in-memory cache
//! bounded in bytes (the oldest entries go first). A still image fitted to
//! its cells is also written to an on-disk cache of optimised variants, so
//! the next process decodes a tiny PNG instead of the source. A variant is
//! named by a SHA-256 of everything it depends on (the source bytes, the
//! size in cells, the cell size and whether it is animated), so no package
//! can name another asset's variant and replace what it draws. A variant
//! read back is decoded only as a PNG of exactly the size its key says, and
//! one is written through a temporary file created afresh in the cache
//! directory (never through an existing file or link).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rich::Segment;
use rich_art::Raster;
use rich_art::decode::DecodeLimits;
use rich_art::graphics::{
    AnimationFrame, CellPixels, FrameBudget, decode_frames, encode_png, fit_to_cells,
};

use sha2::{Digest, Sha256};

use crate::limits::PackageLimits;
use crate::model::{ImageFormat, ImageRef, MicroAsset};

/// SHA-256 of `parts`, each length-prefixed so ("ab", "c") and ("a", "bc")
/// differ, after a tag naming this key's layout. Stable across builds, so
/// on-disk keys stay valid.
pub(crate) fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"rs-rich-micro variant v2");
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An asset's image, ready to draw at one size.
#[derive(Debug)]
#[non_exhaustive]
pub struct Prepared {
    /// The first 64 bits of the SHA-256 of the source bytes, the size in
    /// cells and the cell size: an id for the image within a session.
    pub key: u64,
    /// The width in cells.
    pub cols: usize,
    /// The height in cells.
    pub rows: usize,
    /// The cell size in pixels it was fitted for.
    pub cell: CellPixels,
    /// Fitted to exactly `cols × rows` cells; one frame for a still image.
    pub frames: Vec<AnimationFrame>,
    /// Per-frame protocol escapes, made on first use.
    pub(crate) escapes: OnceLock<Vec<String>>,
    /// Per-frame block cells, one line per row, made on first use.
    pub(crate) blocks: OnceLock<Vec<Vec<Vec<Segment>>>>,
}

impl Prepared {
    fn new(
        key: u64,
        cols: usize,
        rows: usize,
        cell: CellPixels,
        frames: Vec<AnimationFrame>,
    ) -> Self {
        Prepared {
            key,
            cols,
            rows,
            cell,
            frames,
            escapes: OnceLock::new(),
            blocks: OnceLock::new(),
        }
    }

    /// Whether it has more than one frame.
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// One full cycle.
    pub fn duration(&self) -> Duration {
        self.frames.iter().map(|frame| frame.delay).sum()
    }

    /// The frame that shows `elapsed` into playback (looping), and how long
    /// until the next one.
    pub fn frame_at(&self, elapsed: Duration) -> (usize, Option<Duration>) {
        let total = self.duration();
        if !self.animated() || total.is_zero() {
            return (0, None);
        }
        let mut at = Duration::from_nanos((elapsed.as_nanos() % total.as_nanos()) as u64);
        for (index, frame) in self.frames.iter().enumerate() {
            if at < frame.delay {
                return (index, Some(frame.delay - at));
            }
            at -= frame.delay;
        }
        (0, Some(self.frames[0].delay))
    }

    /// Bytes its frames take.
    fn weight(&self) -> usize {
        self.frames
            .iter()
            .map(|frame| frame.image.rgba().len())
            .sum()
    }
}

/// Where an asset's images come from and what they are drawn as.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Identity {
    name: String,
    origin: String,
    image: String,
    cols: usize,
    rows: usize,
    cell: CellPixels,
    animate: bool,
}

/// The in-memory cache, bounded in bytes, plus an optional on-disk cache.
///
/// ```
/// use rich_art::graphics::CellPixels;
/// use rich_micro::cache::ImageCache;
/// use rich_micro::{MicroRegistry, PackageLimits};
///
/// let registry = MicroRegistry::builtin();
/// let asset = registry.require("status/success")?;
/// let mut cache = ImageCache::new(ImageCache::DEFAULT_BUDGET, None);
/// let prepared = cache
///     .prepare(asset, CellPixels::new(8, 16), false, &PackageLimits::default())
///     .expect("a built-in asset decodes");
/// // Fitted to its 2×1 cells at 8×16 pixels a cell.
/// assert_eq!(prepared.frames[0].image.dimensions(), (16, 16));
/// assert_eq!(cache.len(), 1);
/// # Ok::<(), rich_micro::MicroError>(())
/// ```
#[derive(Debug)]
pub struct ImageCache {
    entries: HashMap<Identity, Arc<Prepared>>,
    order: VecDeque<Identity>,
    used: usize,
    budget: usize,
    disk: Option<PathBuf>,
    /// Identities that failed to load, so they are not retried every frame.
    failed: HashMap<Identity, ()>,
}

impl ImageCache {
    /// Default bound on the decoded frames kept in memory: 32 MiB.
    pub const DEFAULT_BUDGET: usize = 32 << 20;

    /// A cache holding at most `budget` bytes of decoded frames in memory,
    /// and, with `disk`, prepared images on disk there too.
    pub fn new(budget: usize, disk: Option<PathBuf>) -> ImageCache {
        ImageCache {
            entries: HashMap::new(),
            order: VecDeque::new(),
            used: 0,
            budget,
            disk,
            failed: HashMap::new(),
        }
    }

    /// Bytes the cached frames take.
    pub fn used(&self) -> usize {
        self.used
    }

    /// Entries held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `asset` ready to draw at `cell` pixels per cell, animated when
    /// `animate` and it has an animation. `None` when it has no image, or its
    /// image will not load or decode within `limits`.
    pub fn prepare(
        &mut self,
        asset: &MicroAsset,
        cell: CellPixels,
        animate: bool,
        limits: &PackageLimits,
    ) -> Option<Arc<Prepared>> {
        let (image, animated) = pick(asset, animate)?;
        let identity = Identity {
            name: asset.name().to_string(),
            origin: asset.origin().to_string(),
            image: image.path.clone(),
            cols: asset.cols(),
            rows: asset.size().rows(),
            cell,
            animate: animated,
        };
        if let Some(found) = self.entries.get(&identity) {
            return Some(Arc::clone(found));
        }
        if self.failed.contains_key(&identity) {
            return None;
        }
        let prepared = self.load(asset, image, animated, &identity, limits);
        match prepared {
            Some(prepared) => {
                let prepared = Arc::new(prepared);
                self.insert(identity, Arc::clone(&prepared));
                Some(prepared)
            }
            None => {
                self.failed.insert(identity, ());
                None
            }
        }
    }

    fn insert(&mut self, identity: Identity, prepared: Arc<Prepared>) {
        self.used += prepared.weight();
        self.order.push_back(identity.clone());
        self.entries.insert(identity, prepared);
        while self.used > self.budget && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.entries.remove(&oldest) {
                self.used -= gone.weight();
            }
        }
    }

    fn load(
        &self,
        asset: &MicroAsset,
        image: &ImageRef,
        animated: bool,
        identity: &Identity,
        limits: &PackageLimits,
    ) -> Option<Prepared> {
        let bytes = asset.read_variant(image, limits).ok()?;
        let (cols, rows) = (identity.cols, identity.rows);
        let digest = digest(&[
            &bytes,
            &(cols as u64).to_le_bytes(),
            &(rows as u64).to_le_bytes(),
            &identity.cell.width().to_le_bytes(),
            &identity.cell.height().to_le_bytes(),
            &[u8::from(animated)],
        ]);
        let key = u64::from_le_bytes(digest[..8].try_into().expect("8 bytes"));
        if !animated && let Some(fitted) = self.disk_get(&digest, cols, rows, identity.cell) {
            return Some(Prepared::new(
                key,
                cols,
                rows,
                identity.cell,
                vec![still(fitted)],
            ));
        }
        let budget = FrameBudget::default()
            .max_bytes(usize::try_from(limits.max_decoded_bytes).unwrap_or(usize::MAX))
            .max_frames(limits.max_frames as usize);
        let decoded = crate::image::decode_package(&bytes, limits, budget).ok()?;
        let frames = if animated {
            let (width, height) = identity.cell.span(cols, rows);
            rich_art::graphics::resample(&decoded, width, height, budget)
        } else {
            let first = decoded.into_iter().next()?;
            let fitted = fit_to_cells(&first.image, cols, rows, identity.cell);
            self.disk_put(&digest, &fitted);
            vec![still(fitted)]
        };
        if frames.is_empty() {
            return None;
        }
        Some(Prepared::new(key, cols, rows, identity.cell, frames))
    }

    fn disk_path(&self, digest: &[u8; 32]) -> Option<PathBuf> {
        Some(self.disk.as_ref()?.join(format!("{}.png", hex(digest))))
    }

    fn disk_get(
        &self,
        digest: &[u8; 32],
        cols: usize,
        rows: usize,
        cell: CellPixels,
    ) -> Option<Raster> {
        let path = self.disk_path(digest)?;
        let (width, height) = cell.span(cols, rows);
        let pixels = u64::from(width) * u64::from(height);
        // A variant is a small PNG: anything larger is not one this cache
        // wrote, and is not read.
        let bytes = read_regular(&path, pixels.saturating_mul(4).saturating_add(64 << 10))?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        // Decoded only as a PNG of the size the key says: a file that is not
        // what the key says is ignored, before its pixels are decoded.
        let limits = DecodeLimits::default()
            .max_pixels(pixels)
            .max_bytes(pixels * 4)
            .max_frames(1);
        let mut frames = decode_frames(&bytes, &limits).ok()?;
        if frames.canvas() != (width, height) {
            return None;
        }
        let image = frames.next()?.ok()?.image;
        (image.dimensions() == (width, height)).then_some(image)
    }

    fn disk_put(&self, digest: &[u8; 32], image: &Raster) {
        let Some(path) = self.disk_path(digest) else {
            return;
        };
        if path.exists() {
            return;
        }
        let Some(png) = encode_png(image) else {
            return;
        };
        let _ = write_atomically(&path, &png);
    }
}

fn still(image: Raster) -> AnimationFrame {
    AnimationFrame {
        image,
        delay: Duration::from_millis(100),
    }
}

/// Read `path` if it is a regular file of at most `limit` bytes: opened
/// without waiting on a FIFO, and checked as opened.
fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = crate::package::open_regular(path).ok()?;
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// Write `bytes` to `path` through a temporary file in its directory,
/// created afresh (`create_new`: an existing file or a symbolic link at that
/// name is never written through), then renamed over `path`.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("micro");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    let mut attempt = 0;
    let (temporary, mut file) = loop {
        let temporary = dir.join(format!(
            ".{name}.{}.{nanos:08x}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && attempt < 8 => {
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    written
        .and_then(|()| std::fs::rename(&temporary, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
}

/// The image to draw `asset` from: its animation when `animate` and it has
/// one this build decodes (GIF, APNG, WebP), else its still image, else the first
/// image of its animation or frame sequence. And whether it is animated.
fn pick(asset: &MicroAsset, animate: bool) -> Option<(&ImageRef, bool)> {
    let variants = asset.variants();
    let decodable = |image: &&ImageRef| {
        matches!(
            image.info.format,
            ImageFormat::Png | ImageFormat::Apng | ImageFormat::Gif | ImageFormat::WebP
        )
    };
    if animate
        && let Some(animation) = variants.animation.as_ref().filter(decodable)
        && animation.info.frames > 1
    {
        return Some((animation, true));
    }
    variants
        .static_image
        .as_ref()
        .filter(decodable)
        .or(variants.animation.as_ref().filter(decodable))
        .or(variants.frames.iter().find(decodable))
        .map(|image| (image, false))
}

/// The user cache directory for micro assets: `RICH_CACHE_DIR/micro`, else
/// `$XDG_CACHE_HOME/rich/micro` (an absolute `XDG_CACHE_HOME`; a relative
/// one is ignored, as the XDG specification says),
/// `~/Library/Caches/rich/micro` on macOS,
/// `%LOCALAPPDATA%\rich\cache\micro` on Windows, `~/.cache/rich/micro`
/// elsewhere.
pub fn user_cache_dir() -> Option<PathBuf> {
    cache_dir_from(|name| std::env::var_os(name))
}

/// [`user_cache_dir`], reading the variables through `var`.
fn cache_dir_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let var = |name: &str| var(name).filter(|v| !v.is_empty());
    if let Some(dir) = var("RICH_CACHE_DIR") {
        return Some(PathBuf::from(dir).join("micro"));
    }
    if cfg!(windows) {
        return var("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("rich").join("cache").join("micro"));
    }
    if let Some(dir) = var("XDG_CACHE_HOME").map(PathBuf::from)
        && dir.is_absolute()
    {
        return Some(dir.join("rich").join("micro"));
    }
    let home = PathBuf::from(var("HOME")?);
    if cfg!(target_os = "macos") {
        Some(
            home.join("Library")
                .join("Caches")
                .join("rich")
                .join("micro"),
        )
    } else {
        Some(home.join(".cache").join("rich").join("micro"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_separate_parts() {
        assert_ne!(digest(&[b"ab", b"c"]), digest(&[b"a", b"bc"]));
        assert_ne!(digest(&[b"ab", b""]), digest(&[b"ab"]));
        assert_eq!(digest(&[b"x"]), digest(&[b"x"]));
        assert_eq!(hex(&[0, 0xab]), "00ab");
    }

    #[test]
    fn a_relative_xdg_cache_home_is_ignored() {
        let vars = |xdg: &'static str| {
            move |name: &str| match name {
                "XDG_CACHE_HOME" => Some(xdg.into()),
                "HOME" => Some("/home/u".into()),
                _ => None,
            }
        };
        if cfg!(any(windows, target_os = "macos")) {
            return;
        }
        assert_eq!(
            cache_dir_from(vars("/c")),
            Some(PathBuf::from("/c/rich/micro"))
        );
        assert_eq!(
            cache_dir_from(vars("cache")),
            Some(PathBuf::from("/home/u/.cache/rich/micro"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn writes_never_go_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::write(&outside, b"keep").unwrap();
        let cache = dir.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        let path = cache.join("v.png");
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        write_atomically(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
        assert!(
            !std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // No temporary file is left behind.
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
    }

    #[test]
    fn a_cached_variant_is_read_only_at_the_size_its_key_says() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ImageCache::new(1 << 20, Some(dir.path().to_path_buf()));
        let digest = digest(&[b"x"]);
        let path = cache.disk_path(&digest).unwrap();
        let cell = CellPixels::DEFAULT;
        // The right size reads back.
        let fitted = Raster::filled(16, 16, [1, 2, 3, 255]);
        cache.disk_put(&digest, &fitted);
        assert_eq!(cache.disk_get(&digest, 2, 1, cell), Some(fitted));
        // Another size, or a header claiming a huge canvas, is ignored.
        std::fs::write(
            &path,
            encode_png(&Raster::filled(4000, 4000, [0; 4])).unwrap(),
        )
        .unwrap();
        assert_eq!(cache.disk_get(&digest, 2, 1, cell), None);
        std::fs::write(&path, b"GIF89a not a png").unwrap();
        assert_eq!(cache.disk_get(&digest, 2, 1, cell), None);
    }

    #[test]
    fn frames_are_time_indexed_and_loop() {
        let frame = |ms| AnimationFrame {
            image: Raster::filled(1, 1, [0, 0, 0, 0]),
            delay: Duration::from_millis(ms),
        };
        let prepared = Prepared::new(1, 2, 1, CellPixels::DEFAULT, vec![frame(100), frame(50)]);
        assert_eq!(
            prepared.frame_at(Duration::ZERO),
            (0, Some(Duration::from_millis(100)))
        );
        assert_eq!(
            prepared.frame_at(Duration::from_millis(120)),
            (1, Some(Duration::from_millis(30)))
        );
        assert_eq!(prepared.frame_at(Duration::from_millis(150)).0, 0);
        let still = Prepared::new(1, 2, 1, CellPixels::DEFAULT, vec![frame(100)]);
        assert_eq!(still.frame_at(Duration::from_secs(9)), (0, None));
    }
}
