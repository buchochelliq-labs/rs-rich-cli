//! rs-rich-micro's image header reader (`image::sniff`), then the decode a
//! package image gets when it is drawn (`Pipeline::process_package_bytes`,
//! which checks the header against the package limits first).
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::MAX_PARSE_INPUT;
use rich_micro::pipeline::Pipeline;
use rich_micro::{CellSize, Limits};

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(MAX_PARSE_INPUT)];
    let limits = Limits::default();
    if rich_micro::image::sniff(data, limits.max_frames).is_ok() {
        let _ = Pipeline::new(CellSize::default()).process_package_bytes(data, &limits);
    }
});
