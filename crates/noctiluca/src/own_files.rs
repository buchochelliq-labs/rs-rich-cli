//! The files Noctiluca keeps about its user (the history, the session, the
//! bookmarks): readable by their owner only, on Unix, in a directory that
//! is the owner's only too. Elsewhere the data directory's own permissions
//! hold.

use std::io::{self, Write};
use std::path::Path;

/// Write `bytes` to `path` in one step, as rs-rich-intuituive's
/// `write_atomic` does, the file its owner's only whatever it was before.
/// Missing directories are made, the owner's only; one that is there keeps
/// its mode, as it may be a directory the caller shares.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(dir)?;
    }
    let name = path
        .file_name()
        .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    // One left by a process of this number that was killed, whose mode is
    // not known.
    let _ = std::fs::remove_file(&temp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&temp).and_then(|mut out| {
        out.write_all(bytes)?;
        out.sync_all()
    });
    written
        .and_then(|()| std::fs::rename(&temp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
}

/// Make Noctiluca's own data directory and the files it keeps there their
/// owner's only: earlier versions left them as the umask did. Only for the
/// directory Noctiluca names itself; what a link leads to is the user's
/// choice and is left alone. A mode that cannot be changed is no reason
/// not to start.
#[cfg(unix)]
pub(crate) fn tighten(data: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let own = |path: &Path, mode: u32| {
        let Ok(found) = std::fs::symlink_metadata(path) else {
            return false;
        };
        if found.is_symlink() {
            return false;
        }
        if found.permissions().mode() & 0o077 != 0 {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
        }
        true
    };
    if own(data, 0o700) {
        for name in ["history.tsv", "session.tsv", "bookmarks.toml"] {
            own(&data.join(name), 0o600);
        }
    }
}

#[cfg(not(unix))]
pub(crate) fn tighten(_: &Path) {}
