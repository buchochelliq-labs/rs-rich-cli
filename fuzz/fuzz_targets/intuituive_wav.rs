//! intuiTUIve's WAV reader (`audio::wav`), read to its end a buffer at a
//! time: the bytes are written to a file of this process's own, since the
//! reader opens a path.
#![no_main]

use std::path::PathBuf;
use std::sync::OnceLock;

use intuituive::audio::{Source, wav};
use libfuzzer_sys::fuzz_target;

/// A `.wav` path in the temporary directory, one per process.
fn path() -> &'static PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        std::env::temp_dir().join(format!("intuituive-fuzz-{}.wav", std::process::id()))
    })
}

fuzz_target!(|data: &[u8]| {
    if std::fs::write(path(), data).is_err() {
        return;
    }
    if let Ok(mut reader) = wav(path(), 256) {
        // A header can claim far more frames than the file holds: read at
        // most what the bytes could be.
        for _ in 0..=data.len() {
            match reader.next_buffer() {
                Some(Ok(_)) => {}
                _ => break,
            }
        }
    }
});
