//! intuiTUIve's file-type sniffing (`files::filetype::mime_from_bytes`),
//! from a file's first bytes, then the style its type gets.
#![no_main]

use intuituive::files::filetype::{FileFlags, mime_from_bytes, style_for};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(mime) = mime_from_bytes(data) {
        let _ = style_for(mime, FileFlags::new());
    }
});
