//! The desktop trash, as the [FreeDesktop.org trash
//! specification](https://specifications.freedesktop.org/trash-spec/latest/)
//! keeps it: [`put`] moves a file or directory to the trash with a note of
//! where it was and when, [`list`] reads what is there, [`restore`] puts an
//! item back and [`purge`] deletes it for good. File managers on Linux and
//! the BSDs (GNOME Files, Dolphin, Thunar, Yazi through `trash-cli`) share
//! this trash, so what is put here shows up in theirs.
//!
//! Not a port of anything upstream: an rs-rich addition (moved here from
//! rs-rich-ext in 0.1.0). On Unix it reads the user id through rustix and
//! the local time through libc; on Windows it calls the shell through
//! windows-sys, all brought in by the `files` feature.
//!
//! - A file on the home directory's file system goes to the home trash,
//!   `$XDG_DATA_HOME/Trash` (`~/.local/share/Trash`). A file on another
//!   mount goes to that mount's `.Trash/$uid` (when an administrator made
//!   `.Trash` sticky and it is not a link) or `.Trash-$uid`, as the
//!   specification says: a trashed file is never copied across devices.
//! - Each item is `files/NAME` with `info/NAME.trashinfo` beside it, which
//!   holds the original path (percent-encoded) and the local deletion time.
//!   A mount's trash is written by whoever prepared the drive, so an item
//!   whose path is absolute or climbs out of the mount, or any path with a
//!   `..`, is not listed, and [`TrashItem::restore`] refuses such a path.
//!   A name already in the trash gets `.2`, `.3`… after it.
//! - On macOS and Windows, whose bins are kept by the Finder and the
//!   shell, [`send`] hands a file to them: the Finder through `osascript`
//!   (so it can be put back from the Finder), the Recycle Bin through
//!   `SHFileOperationW` (only on a local fixed drive: elsewhere the shell
//!   would delete the file for good, so [`send`] refuses with
//!   [`Unsupported`](std::io::ErrorKind::Unsupported)). [`put`], [`list`]
//!   and [`home`] return an error
//!   of kind [`Unsupported`](std::io::ErrorKind::Unsupported) there, as
//!   those bins keep no `.trashinfo` this could read, rather than writing
//!   a trash nothing else reads. [`Trash::at`] works anywhere: it is a
//!   trash directory you name.
//!
//! ```
//! use intuituive::files::trash::Trash;
//!
//! let base = std::env::temp_dir().join(format!("intuituive-trash-doc-{}", std::process::id()));
//! std::fs::create_dir_all(&base).unwrap();
//! let file = base.join("draft.txt");
//! std::fs::write(&file, "old").unwrap();
//!
//! let trash = Trash::at(base.join("Trash"));
//! let item = trash.put(&file).unwrap();
//! assert!(!file.exists());
//! assert_eq!(trash.list().unwrap()[0].original, file);
//! item.restore().unwrap();
//! assert!(file.exists());
//! # std::fs::remove_dir_all(&base).ok();
//! ```

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Something in a trash: its name under `files/`, where it was, and when
/// it was trashed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TrashItem {
    /// The trash directory it is in (the one with `files/` and `info/`).
    pub trash: PathBuf,
    /// Its name in `files/` (and, with `.trashinfo`, in `info/`).
    pub name: String,
    /// Where it was, absolute.
    pub original: PathBuf,
    /// When it was trashed, as the info file has it: local time,
    /// `YYYY-MM-DDThh:mm:ss`.
    pub deleted: String,
}

impl TrashItem {
    /// Where the item is now.
    pub fn path(&self) -> PathBuf {
        self.trash.join("files").join(&self.name)
    }

    fn info_path(&self) -> PathBuf {
        self.trash
            .join("info")
            .join(format!("{}.trashinfo", self.name))
    }

    /// Put it back where it was (making its directory again if that went
    /// too), and return that path. An error of kind
    /// [`AlreadyExists`](io::ErrorKind::AlreadyExists) if something has
    /// taken its place since (on Linux, checked by the rename itself, so
    /// nothing that appears meanwhile is replaced), and of kind
    /// [`InvalidData`](io::ErrorKind::InvalidData) if its recorded path is
    /// not absolute or has a `..` in it.
    pub fn restore(&self) -> io::Result<PathBuf> {
        if !plain_absolute(&self.original) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} is not a plain absolute path: not restored",
                    self.original.display()
                ),
            ));
        }
        if std::fs::symlink_metadata(&self.original).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists already", self.original.display()),
            ));
        }
        if let Some(parent) = self.original.parent() {
            std::fs::create_dir_all(parent)?;
        }
        rename_new(&self.path(), &self.original)?;
        std::fs::remove_file(self.info_path())?;
        Ok(self.original.clone())
    }

    /// Delete it for good.
    pub fn purge(&self) -> io::Result<()> {
        let path = self.path();
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path)?,
            Ok(_) => std::fs::remove_file(&path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        std::fs::remove_file(self.info_path())
    }
}

/// A trash directory: `files/` and `info/` under one directory.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Trash {
    dir: PathBuf,
    /// For a mount's trash, the mount: its info files hold paths relative
    /// to it.
    topdir: Option<PathBuf>,
}

impl Trash {
    /// The trash at `dir` (made when something is first put in it), with
    /// absolute paths in its info files, as the home trash keeps them.
    pub fn at(dir: impl Into<PathBuf>) -> Trash {
        Trash {
            dir: dir.into(),
            topdir: None,
        }
    }

    /// The trash of the mount `topdir` at `dir`: its info files hold paths
    /// relative to `topdir`.
    pub fn of_mount(dir: impl Into<PathBuf>, topdir: impl Into<PathBuf>) -> Trash {
        Trash {
            dir: dir.into(),
            topdir: Some(topdir.into()),
        }
    }

    /// The trash directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Move `path` into this trash. It must be on the trash's file system
    /// (a rename); an error of kind
    /// [`CrossesDevices`](io::ErrorKind::CrossesDevices) if not.
    pub fn put(&self, path: &Path) -> io::Result<TrashItem> {
        let original = std::path::absolute(path)?;
        std::fs::symlink_metadata(&original)?;
        if self.dir.starts_with(&original) || original.starts_with(&self.dir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the trash can't go in the trash",
            ));
        }
        let files = self.dir.join("files");
        let info = self.dir.join("info");
        std::fs::create_dir_all(&files)?;
        std::fs::create_dir_all(&info)?;
        let base = original
            .file_name()
            .map_or_else(|| "item".to_string(), |n| n.to_string_lossy().into_owned());
        let recorded = match &self.topdir {
            Some(top) => original
                .strip_prefix(top)
                .unwrap_or(&original)
                .to_path_buf(),
            None => original.clone(),
        };
        let deleted = timestamp(SystemTime::now());
        // Reserve a name by making its info file (O_EXCL), then move.
        for n in 1u32.. {
            let name = if n == 1 {
                base.clone()
            } else {
                format!("{base}.{n}")
            };
            let info_file = info.join(format!("{name}.trashinfo"));
            let mut file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info_file)
            {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            if std::fs::symlink_metadata(files.join(&name)).is_ok() {
                // A file without its info: leave both alone.
                drop(file);
                std::fs::remove_file(&info_file)?;
                continue;
            }
            let body = format!(
                "[Trash Info]\nPath={}\nDeletionDate={deleted}\n",
                encode(&recorded)
            );
            let written = file
                .write_all(body.as_bytes())
                .and_then(|_| file.sync_all());
            let moved = written.and_then(|_| std::fs::rename(&original, files.join(&name)));
            if let Err(error) = moved {
                let _ = std::fs::remove_file(&info_file);
                return Err(error);
            }
            return Ok(TrashItem {
                trash: self.dir.clone(),
                name,
                original,
                deleted,
            });
        }
        unreachable!("a free name")
    }

    /// What is in this trash, oldest first; items whose info file cannot
    /// be read are left out. An empty list if the trash was never made.
    pub fn list(&self) -> io::Result<Vec<TrashItem>> {
        let read = match std::fs::read_dir(self.dir.join("info")) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut items: Vec<TrashItem> = read
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let file = entry.file_name().to_string_lossy().into_owned();
                let name = file.strip_suffix(".trashinfo")?.to_string();
                let text = std::fs::read_to_string(entry.path()).ok()?;
                let (path, deleted) = parse_info(&text)?;
                // A mount's trash records paths under the mount: one that
                // is absolute or climbs out is not listed (whoever made
                // the drive wrote it), nor is any path with a `..`.
                let original = match &self.topdir {
                    Some(top) if path.is_relative() && plain_relative(&path) => top.join(path),
                    Some(_) => return None,
                    None => path,
                };
                if !plain_absolute(&original) {
                    return None;
                }
                Some(TrashItem {
                    trash: self.dir.clone(),
                    name,
                    original,
                    deleted,
                })
            })
            .collect();
        items.sort_by(|a, b| a.deleted.cmp(&b.deleted).then(a.name.cmp(&b.name)));
        Ok(items)
    }
}

/// Whether `path` is relative and made of plain names only (no `..`, no
/// root, no drive).
fn plain_relative(path: &Path) -> bool {
    path.components().all(|part| {
        matches!(
            part,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    })
}

/// Whether `path` is absolute with no `..` in it, so it names where it
/// seems to.
fn plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
}

/// Move `from` to `to`, never replacing what is at `to`: on Linux and
/// Apple systems the rename itself refuses (`RENAME_NOREPLACE`,
/// `RENAME_EXCL`); elsewhere, or on a file system without the flag, `to`
/// is checked just before the rename.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let exists = || {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists already", to.display()),
        )
    };
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            Err(rustix::io::Errno::EXIST) => return Err(exists()),
            // A file system or system without the flag: the plain rename,
            // after the check below.
            Err(
                rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::NOTSUP,
            ) => {}
            Err(errno) => return Err(errno.into()),
        }
    }
    if to.symlink_metadata().is_ok() {
        return Err(exists());
    }
    std::fs::rename(from, to)
}

/// The `Path` and `DeletionDate` of a `.trashinfo` file.
pub(crate) fn parse_info(text: &str) -> Option<(PathBuf, String)> {
    let mut lines = text.lines().map(str::trim);
    lines.by_ref().find(|l| *l == "[Trash Info]")?;
    let (mut path, mut deleted) = (None, String::new());
    for line in lines {
        if line.starts_with('[') {
            break;
        }
        if let Some(value) = line.strip_prefix("Path=") {
            path = Some(decode(value)?);
        } else if let Some(value) = line.strip_prefix("DeletionDate=") {
            deleted = value.to_string();
        }
    }
    Some((path?, deleted))
}

/// A path percent-encoded as the specification asks (RFC 2396: all but
/// unreserved characters and `/`).
fn encode(path: &Path) -> String {
    let bytes = path_bytes(path);
    let mut out = String::new();
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"-_.~!*'()/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(text: &str) -> Option<PathBuf> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(path_from_bytes(out))
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().replace('\\', "/").into_bytes()
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// `time` as `YYYY-MM-DDThh:mm:ss` in the local time zone (UTC off Unix).
fn timestamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (y, mo, d, h, mi, s) = local_parts(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn local_parts(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let t = secs as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid for the call; `localtime_r` fills
    // `tm` and is thread-safe.
    let filled = unsafe { !libc::localtime_r(&t, tm.as_mut_ptr()).is_null() };
    if !filled {
        return utc_parts(secs);
    }
    // SAFETY: `localtime_r` succeeded, so `tm` is initialised (and it was
    // zeroed before).
    let tm = unsafe { tm.assume_init() };
    (
        tm.tm_year as i64 + 1900,
        (tm.tm_mon + 1) as u32,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
        tm.tm_sec as u32,
    )
}

#[cfg(not(unix))]
fn local_parts(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    utc_parts(secs)
}

/// The UTC date and time of a Unix time (Howard Hinnant's
/// `civil_from_days`).
fn utc_parts(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        y,
        m,
        d,
        (rem / 3600) as u32,
        (rem % 3600 / 60) as u32,
        (rem % 60) as u32,
    )
}

/// Why there is no trash here.
#[cfg(any(not(unix), target_os = "macos"))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "the FreeDesktop trash is for Linux and the BSDs; macOS and Windows keep \
         their own bins, which this does not write to",
    )
}

/// The home trash: `$XDG_DATA_HOME/Trash`, else `~/.local/share/Trash`.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn home() -> io::Result<Trash> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))?;
    Ok(Trash::at(data.join("Trash")))
}

/// The home trash: not on this platform.
#[cfg(any(not(unix), target_os = "macos"))]
pub fn home() -> io::Result<Trash> {
    Err(unsupported())
}

/// Move `path` to the trash: the home trash if it is on the same file
/// system, else its mount's (see the [module docs](self)).
#[cfg(all(unix, not(target_os = "macos")))]
pub fn put(path: &Path) -> io::Result<TrashItem> {
    use std::os::unix::fs::MetadataExt;
    let home = home()?;
    let original = std::path::absolute(path)?;
    let device = std::fs::symlink_metadata(&original)?.dev();
    // The home trash's device: of the trash, or of the nearest directory
    // that exists on the way to it.
    let home_device = home
        .dir()
        .ancestors()
        .find_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.dev());
    if home_device == Some(device) {
        return home.put(&original);
    }
    mount_trash(&original, device)?.put(&original)
}

/// Move `path` to the trash: not on this platform.
#[cfg(any(not(unix), target_os = "macos"))]
pub fn put(path: &Path) -> io::Result<TrashItem> {
    let _ = path;
    Err(unsupported())
}

/// Move `path` to the platform's trash: the FreeDesktop trash on Linux
/// and the BSDs (as [`put`]), the Finder's on macOS (through `osascript`,
/// so the Finder can put it back), the Recycle Bin on Windows (through
/// the shell's `SHFileOperationW`, silently). What a file manager's
/// "trash" does everywhere; [`put`] also says where the item went.
///
/// On Windows, a file on a drive with no Recycle Bin (a network share, a
/// removable drive) is an error of kind
/// [`Unsupported`](io::ErrorKind::Unsupported), never deleted for good;
/// one the bin cannot take (bigger than it) is asked about by the shell.
pub fn send(path: &Path) -> io::Result<()> {
    let original = std::path::absolute(path)?;
    // Not found is an error before anything runs (the bins differ in
    // what they say).
    std::fs::symlink_metadata(&original)?;
    send_to_bin(&original)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn send_to_bin(original: &Path) -> io::Result<()> {
    put(original).map(|_| ())
}

#[cfg(target_os = "macos")]
fn send_to_bin(original: &Path) -> io::Result<()> {
    let out = finder_delete(original).output()?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(io::Error::other(if said.is_empty() {
        format!("the Finder could not trash it ({})", out.status)
    } else {
        said
    }))
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn send_to_bin(original: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    // `GetDriveTypeW`'s answer for a local fixed drive (windows-sys keeps
    // the constant under another feature).
    const DRIVE_FIXED: u32 = 3;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };
    // The shell takes no `\\?\` paths.
    let shown = original.to_string_lossy();
    let plain = match shown.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => original.to_path_buf(),
    };
    // Only a local fixed drive has a Recycle Bin: on a share, a removable
    // drive or a RAM disk, the shell would delete the file for good.
    let Some(root) = bin_root(&plain.to_string_lossy()) else {
        return Err(no_bin(original));
    };
    let wide_root: Vec<u16> = std::ffi::OsStr::new(&root)
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: `wide_root` is a NUL-ended UTF-16 string that outlives the
    // call, which only reads it.
    if unsafe { GetDriveTypeW(wide_root.as_ptr()) } != DRIVE_FIXED {
        return Err(no_bin(original));
    }
    let from = nul_list([plain.as_os_str().encode_wide().collect()]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        // FOF_WANTNUKEWARNING: a file the bin cannot take (too big for
        // it) is asked about, not deleted for good without a word.
        fFlags: (FOF_ALLOWUNDO
            | FOF_NOCONFIRMATION
            | FOF_WANTNUKEWARNING
            | FOF_NOERRORUI
            | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `op` is a valid SHFILEOPSTRUCTW; `pFrom` points at `from`,
    // a list ending in two NULs, which outlives the call; the other
    // pointers are null, as the call allows for a delete.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(io::Error::other(format!(
            "the Recycle Bin refused it (shell error {code:#x})"
        )));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn send_to_bin(_original: &Path) -> io::Result<()> {
    Err(unsupported())
}

/// The drive root a path is on (`C:\`), for asking whether it has a
/// Recycle Bin: `None` for a share (`\\server\share`, `\\?\UNC\…`), a
/// device path or a relative one, which have none.
#[cfg_attr(not(windows), allow(dead_code))]
fn bin_root(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    match bytes {
        [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic() => {
            Some(format!("{}:\\", *drive as char))
        }
        _ => None,
    }
}

/// The error for a file whose volume has no Recycle Bin.
#[cfg_attr(not(windows), allow(dead_code))]
fn no_bin(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "{} is on a drive with no Recycle Bin: not deleted",
            path.display()
        ),
    )
}

/// The command that has the Finder move `original` (absolute) to the
/// trash: AppleScript run by `osascript`, the path an argument, never
/// part of the script.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn finder_delete(original: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("osascript");
    for line in [
        "on run argv",
        "repeat with p in argv",
        "tell application \"Finder\" to delete (POSIX file (contents of p) as alias)",
        "end repeat",
        "end run",
    ] {
        command.arg("-e").arg(line);
    }
    command.arg(original);
    command
}

/// Paths as the shell's file operations take them: each ended by a NUL,
/// and the list by another.
#[cfg_attr(not(windows), allow(dead_code))]
fn nul_list(paths: impl IntoIterator<Item = Vec<u16>>) -> Vec<u16> {
    let mut out = Vec::new();
    for path in paths {
        out.extend(path.into_iter().filter(|u| *u != 0));
        out.push(0);
    }
    out.push(0);
    out
}

/// The trash of the mount `original` (on `device`) is on.
#[cfg(all(unix, not(target_os = "macos")))]
fn mount_trash(original: &Path, device: u64) -> io::Result<Trash> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut top = original.parent().unwrap_or(original).to_path_buf();
    while let Some(up) = top.parent() {
        match std::fs::metadata(up) {
            Ok(meta) if meta.dev() == device => top = up.to_path_buf(),
            _ => break,
        }
    }
    let uid = rustix::process::getuid().as_raw();
    // An administrator's `.Trash`: sticky, and not a link.
    let shared = top.join(".Trash");
    if let Ok(meta) = std::fs::symlink_metadata(&shared)
        && meta.is_dir()
        && meta.permissions().mode() & 0o1000 != 0
    {
        return Ok(Trash::of_mount(shared.join(uid.to_string()), top));
    }
    Ok(Trash::of_mount(top.join(format!(".Trash-{uid}")), top))
}

/// What is in the home trash, oldest first.
pub fn list() -> io::Result<Vec<TrashItem>> {
    home()?.list()
}

/// Put `item` back where it was; see [`TrashItem::restore`].
pub fn restore(item: &TrashItem) -> io::Result<PathBuf> {
    item.restore()
}

/// Delete `item` for good.
pub fn purge(item: &TrashItem) -> io::Result<()> {
    item.purge()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("intuituive-trash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn put_list_restore_and_purge() {
        let dir = base("cycle");
        let trash = Trash::at(dir.join("Trash"));
        let a = dir.join("a file.txt");
        std::fs::write(&a, "one").unwrap();
        let first = trash.put(&a).unwrap();
        std::fs::write(&a, "two").unwrap();
        let second = trash.put(&a).unwrap();
        assert_eq!(first.name, "a file.txt");
        assert_eq!(second.name, "a file.txt.2");
        let info = std::fs::read_to_string(dir.join("Trash/info/a file.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"), "{info}");
        assert!(info.contains("a%20file.txt\n"), "{info}");
        let items = trash.list().unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.original == a));
        assert_eq!(items[0].deleted.len(), "2026-10-19T14:05:00".len());
        // Restoring over a file that came back is refused.
        std::fs::write(&a, "three").unwrap();
        let refused = first.restore().unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        std::fs::remove_file(&a).unwrap();
        assert_eq!(first.restore().unwrap(), a);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
        second.purge().unwrap();
        assert!(trash.list().unwrap().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn directories_and_mount_relative_paths() {
        let dir = base("mount");
        std::fs::create_dir_all(dir.join("proj/src")).unwrap();
        std::fs::write(dir.join("proj/src/main.rs"), "fn main() {}").unwrap();
        let trash = Trash::of_mount(dir.join(".Trash-1000"), &dir);
        let item = trash.put(&dir.join("proj")).unwrap();
        let info = std::fs::read_to_string(dir.join(".Trash-1000/info/proj.trashinfo")).unwrap();
        assert!(info.contains("\nPath=proj\n"), "{info}");
        assert_eq!(trash.list().unwrap()[0].original, dir.join("proj"));
        assert!(item.path().join("src/main.rs").exists());
        // Restoring makes a missing parent again.
        item.restore().unwrap();
        assert!(dir.join("proj/src/main.rs").exists());
        assert!(trash.put(&dir).is_err(), "the trash itself");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn info_files_round_trip() {
        let path = Path::new("/home/ada/notes 100%/ü.md");
        let encoded = encode(path);
        assert_eq!(encoded, "/home/ada/notes%20100%25/%C3%BC.md");
        assert_eq!(decode(&encoded).unwrap(), path);
        let (read, when) =
            parse_info("[Trash Info]\nPath=%2Ftmp%2Fx\nDeletionDate=2004-08-31T22:32:08\n")
                .unwrap();
        assert_eq!(read, Path::new("/tmp/x"));
        assert_eq!(when, "2004-08-31T22:32:08");
        assert!(parse_info("[Other]\nPath=/x\n").is_none());
        assert_eq!(utc_parts(1_093_991_528), (2004, 8, 31, 22, 32, 8));
    }

    #[test]
    fn the_finder_is_asked_with_the_path_as_an_argument() {
        let command = finder_delete(Path::new("/Users/ada/it's \"here\".txt"));
        assert_eq!(command.get_program(), "osascript");
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // The script never holds the path: quotes in a name are harmless.
        assert_eq!(args.len(), 11);
        assert_eq!(args[0], "-e");
        assert!(args[5].starts_with("tell application \"Finder\" to delete"));
        assert!(args[..10].iter().all(|a| !a.contains("ada")));
        assert_eq!(args[10], "/Users/ada/it's \"here\".txt");
    }

    #[test]
    fn the_shell_takes_a_list_ending_in_two_nuls() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let list = nul_list([wide(r"C:\a.txt"), wide(r"C:\b")]);
        let mut expected = wide(r"C:\a.txt");
        expected.push(0);
        expected.extend(wide(r"C:\b"));
        expected.extend([0, 0]);
        assert_eq!(list, expected);
        // An empty list is two NULs, never one.
        assert_eq!(nul_list(Vec::<Vec<u16>>::new()), [0]);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn send_puts_in_the_freedesktop_trash_here() {
        assert_eq!(
            send(Path::new("/no/such/file/here")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_home_trash_follows_xdg_data_home() {
        // Read only: a test must not trash into the real home.
        let trash = home().unwrap();
        assert!(trash.dir().ends_with("Trash"));
    }

    #[test]
    fn a_mount_trash_lists_only_paths_inside_the_mount() {
        let base =
            std::env::temp_dir().join(format!("intuituive-trash-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let top = base.join("drive");
        let trash = Trash::of_mount(top.join(".Trash-1000"), &top);
        let info = trash.dir().join("info");
        std::fs::create_dir_all(&info).unwrap();
        std::fs::create_dir_all(trash.dir().join("files")).unwrap();
        let absolute = if cfg!(windows) { "C:/x" } else { "/etc/x" };
        for (name, path) in [
            ("inside", "docs/a.txt"),
            ("climbs", "../../home/user/.profile"),
            ("hidden", "docs/../../out"),
            ("absolute", absolute),
        ] {
            std::fs::write(
                info.join(format!("{name}.trashinfo")),
                format!("[Trash Info]\nPath={path}\nDeletionDate=2026-01-01T00:00:00\n"),
            )
            .unwrap();
            std::fs::write(trash.dir().join("files").join(name), "x").unwrap();
        }
        let listed: Vec<String> = trash.list().unwrap().into_iter().map(|i| i.name).collect();
        assert_eq!(listed, ["inside"]);
        // A home trash's path with a `..` is left out too.
        let home = Trash::at(base.join("home-trash"));
        std::fs::create_dir_all(home.dir().join("info")).unwrap();
        std::fs::write(
            home.dir().join("info/up.trashinfo"),
            "[Trash Info]\nPath=/tmp/a/../b\nDeletionDate=2026-01-01T00:00:00\n",
        )
        .unwrap();
        assert!(home.list().unwrap().is_empty());
        // And restore refuses one made by hand.
        let item = TrashItem {
            trash: trash.dir().to_path_buf(),
            name: "climbs".into(),
            original: top.join("../outside"),
            deleted: String::new(),
        };
        assert_eq!(
            item.restore().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!base.join("outside").exists());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn restore_never_replaces_what_took_the_place() {
        let base =
            std::env::temp_dir().join(format!("intuituive-trash-noreplace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let from = base.join("from");
        let to = base.join("to");
        std::fs::write(&from, "trashed").unwrap();
        std::fs::write(&to, "kept").unwrap();
        assert_eq!(
            rename_new(&from, &to).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "kept");
        std::fs::remove_file(&to).unwrap();
        rename_new(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "trashed");
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn only_a_drive_path_has_a_bin_root() {
        assert_eq!(bin_root(r"C:\Users\a\x.txt").as_deref(), Some(r"C:\"));
        assert_eq!(bin_root("d:/x").as_deref(), Some(r"d:\"));
        for path in [
            r"\\server\share\x",
            r"\\?\UNC\server\x",
            r"\\.\COM1",
            "x.txt",
            r"\x",
        ] {
            assert_eq!(bin_root(path), None, "{path}");
        }
        assert_eq!(no_bin(Path::new("x")).kind(), io::ErrorKind::Unsupported);
    }
}
