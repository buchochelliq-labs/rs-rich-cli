//! This process's own temporary directory: where `Ctx::edit_text`'s file
//! and the `files` previewers' output go.
//!
//! It is made fresh, under the system's temporary directory, with a name
//! no one can guess (the process id and a random part) and, on Unix, mode
//! 0700, and it must not exist already: another user cannot have made it
//! first or put links in it. It is removed when SIGTERM, SIGHUP or SIGQUIT
//! ends the process (rs-rich-interact's `on_terminate`), and once it is
//! empty again ([`tidy`]).

use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

/// The directory, once made.
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// This process's private temporary directory, made on first use.
pub(crate) fn dir() -> io::Result<PathBuf> {
    let mut dir = DIR.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = dir.as_ref() {
        return Ok(dir.clone());
    }
    let made = make()?;
    register_teardown();
    *dir = Some(made.clone());
    Ok(made)
}

/// Remove the directory if nothing is left in it; the next [`dir`] makes
/// a new one.
pub(crate) fn tidy() {
    let mut dir = DIR.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(path) = dir.as_ref()
        && std::fs::remove_dir(path).is_ok()
    {
        *dir = None;
    }
}

/// A new directory with a name no one can guess, made by this call.
fn make() -> io::Result<PathBuf> {
    use std::hash::{BuildHasher, Hasher};
    let base = std::env::temp_dir();
    let mut last = None;
    for attempt in 0u32..16 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(attempt);
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        let path = base.join(format!(
            "intuituive-{}-{:016x}",
            std::process::id(),
            hasher.finish()
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("no temporary directory could be made")))
}

/// Remove the directory, whatever is in it, when a signal ends the
/// process; registered once.
fn register_teardown() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        rich_interact::on_terminate(|| {
            // The signal thread: never wait for a lock another thread holds.
            if let Ok(dir) = DIR.try_lock()
                && let Some(path) = dir.as_ref()
            {
                let _ = std::fs::remove_dir_all(path);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directory_is_new_private_and_removed_once_empty() {
        let path = dir().unwrap();
        assert!(path.starts_with(std::env::temp_dir()));
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_dir() && !meta.file_type().is_symlink());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        }
        assert_eq!(dir().unwrap(), path, "made once");
        // A second directory is never one that exists.
        let other = make().unwrap();
        assert_ne!(other, path);
        std::fs::remove_dir(&other).unwrap();
        let held = path.join("held");
        std::fs::write(&held, "x").unwrap();
        tidy();
        assert!(path.exists(), "kept while something is in it");
        std::fs::remove_file(&held).unwrap();
        tidy();
        assert!(!path.exists());
    }
}
