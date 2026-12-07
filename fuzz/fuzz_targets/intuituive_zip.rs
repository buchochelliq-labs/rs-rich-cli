//! intuiTUIve's zip listing (`files::archive::entries_up_to`), as a
//! preview lists an archive (bounded): the bytes are written to a file of
//! this process's own, since the listing reads a path.
#![no_main]

use std::path::PathBuf;
use std::sync::OnceLock;

use intuituive::files::archive;
use libfuzzer_sys::fuzz_target;

/// A `.zip` path in the temporary directory, one per process.
fn path() -> &'static PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        std::env::temp_dir().join(format!("intuituive-fuzz-{}.zip", std::process::id()))
    })
}

fuzz_target!(|data: &[u8]| {
    if std::fs::write(path(), data).is_ok() {
        let _ = archive::entries_up_to(path(), 1_000, 64 * 1024 * 1024);
    }
});
