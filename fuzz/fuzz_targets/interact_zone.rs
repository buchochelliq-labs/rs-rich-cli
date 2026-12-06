//! rs-rich-interact's time zones: a TZif file (`Zone::tzif`, the zoneinfo
//! database's format, which `TZ` and `TZDIR` can point anywhere) and a
//! POSIX `TZ` rule (`Zone::posix`), each then asked for offsets across the
//! years. Counts that do not fit are an error on 32-bit targets too.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};
use rich_interact::datetime::Zone;

/// Moments from before 1900 to after 2100, and the extremes.
const MOMENTS: [i64; 7] = [
    i64::MIN,
    -2_500_000_000,
    0,
    1_700_000_000,
    4_200_000_000,
    253_402_300_799,
    i64::MAX,
];

fuzz_target!(|data: &[u8]| {
    if let Ok(zone) = Zone::tzif(data) {
        for at in MOMENTS {
            let _ = zone.offset_at(at);
        }
    }
    let rule = text(data, MAX_PARSE_INPUT);
    if let Ok(zone) = Zone::posix(&rule) {
        for at in MOMENTS {
            let _ = zone.offset_at(at);
        }
    }
});
