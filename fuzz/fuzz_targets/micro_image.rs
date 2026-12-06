//! rs-rich-micro's image header reader, then the decode a package image
//! gets when it is drawn (`Pipeline::process_package_bytes`, which reads
//! and checks the header against the package limits before decoding).
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::MAX_PARSE_INPUT;
use rich_micro::pipeline::Pipeline;
use rich_micro::{CellSize, PackageLimits};

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(MAX_PARSE_INPUT)];
    let limits = PackageLimits::default();
    let _ = Pipeline::new(CellSize::default()).process_package_bytes(data, &limits);
});
