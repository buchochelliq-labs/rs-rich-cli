//! rs-rich-interact's dates as people type them (`dates::parse`, the
//! grammar `rich date` and the date pickers read) and the `FromStr` of
//! `Date`, `Time` and `DateTime`, each line against a fixed now.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};
use rich_interact::dates::{self, DateOptions};
use rich_interact::datetime::{Date, DateTime, Time};

fuzz_target!(|data: &[u8]| {
    let source = text(data, MAX_PARSE_INPUT);
    let now = DateTime::new(Date::new(2026, 10, 19), Time::new(12, 0, 0));
    for line in source.lines() {
        let _ = dates::parse(line, now);
        let _ = dates::parse_with(line, now, DateOptions::new().week_start(6));
        let _ = dates::parse_date(line, now.date);
        let _ = line.parse::<Date>();
        let _ = line.parse::<Time>();
        let _ = line.parse::<DateTime>();
    }
});
