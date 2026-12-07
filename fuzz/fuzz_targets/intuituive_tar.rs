//! intuiTUIve's tar reader (`files::archive`), as a preview lists an
//! archive: plain, or gzipped when the first byte is odd.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::take_byte;

fuzz_target!(|data: &[u8]| {
    let (mode, rest) = take_byte(data);
    let _ = intuituive::__private::tar_entries(rest, mode & 1 == 1);
});
