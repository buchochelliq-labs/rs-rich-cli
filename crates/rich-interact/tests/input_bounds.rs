//! Input from outside is read within bounds and never panics: TZif files
//! and POSIX rules (any bytes, any moment), zone names, key names, dates
//! and pastes (the crate docs' `# Limits` and `# Security`).

use rich_interact::datetime::{Date, DateTime, MAX_TZIF, Time, Zone, ZoneError};
use rich_interact::headless::{self, Script};
use rich_interact::{Component, Context, Event, Flow, Key, MAX_PASTE, View};

const MOMENTS: [i64; 7] = [
    i64::MIN,
    -2_500_000_000,
    0,
    1_700_000_000,
    4_200_000_000,
    253_402_300_799,
    i64::MAX,
];

/// A TZif header (version 2) with the six counts given, and nothing after.
fn header(counts: [u32; 6]) -> Vec<u8> {
    let mut bytes = b"TZif2".to_vec();
    bytes.resize(20, 0);
    for count in counts {
        bytes.extend_from_slice(&count.to_be_bytes());
    }
    bytes
}

#[test]
fn tzif_counts_that_do_not_fit_are_an_error() {
    for counts in [
        [u32::MAX; 6],
        [0, 0, 0, u32::MAX, 1, 0],
        [0, 0, u32::MAX, 0, 1, 0],
        [0, 0, 0, 0, u32::MAX, u32::MAX],
    ] {
        assert!(matches!(
            Zone::tzif(&header(counts)),
            Err(ZoneError::NotTzif)
        ));
    }
    // Cut short anywhere.
    let mut bytes = header([0, 0, 0, 2, 1, 4]);
    bytes.extend_from_slice(&[0; 12]);
    for cut in 0..bytes.len() {
        let _ = Zone::tzif(&bytes[..cut]);
    }
    // Over the cap, whatever it holds.
    let mut big = header([0, 0, 0, 0, 1, 4]);
    big.resize(MAX_TZIF + 1, 0);
    assert!(Zone::tzif(&big).is_err());
}

#[test]
fn every_moment_has_an_offset() {
    for rule in [
        "CET-1CEST,M3.5.0,M10.5.0/3",
        "EST5EDT",
        "<+0330>-3:30",
        "UTC0",
        "AEST-10AEDT,M10.1.0,M4.1.0/3",
    ] {
        let zone = Zone::posix(rule).unwrap();
        for at in MOMENTS {
            let _ = zone.offset_at(at);
        }
    }
    for at in MOMENTS {
        let _ = Zone::Fixed(3600).offset_at(at);
    }
}

#[test]
fn zone_names_are_words_between_slashes() {
    for name in [
        "../etc/passwd",
        "/etc/localtime",
        "Europe/../../etc",
        "Europe\\Berlin",
        "Europe//Berlin",
        "",
        "Europe/Berlin\0",
    ] {
        assert!(
            matches!(Zone::named(name), Err(ZoneError::NotAName(_))),
            "{name:?}"
        );
    }
}

#[test]
fn key_names_and_dates_from_outside_are_errors_not_panics() {
    for name in [
        "",
        "+",
        "++",
        "ctrl+",
        "ctrl+++",
        "f99999999999",
        "shift+é",
        "\0",
    ] {
        let _ = Key::parse(name);
    }
    let now = DateTime::new(Date::new(2026, 10, 19), Time::new(12, 0, 0));
    for text in [
        "99999999999d",
        "-99999999999y",
        "9999999999999999999mo",
        "9999-12-31 23:59",
        "0000-01-01",
        "2026-02-30",
        "24:00",
    ] {
        let _ = rich_interact::dates::parse(text, now);
        let _ = text.parse::<DateTime>();
    }
}

/// Answers with the length of the first paste.
struct PasteLength;

impl Component for PasteLength {
    type Output = usize;

    fn handle(&mut self, event: &Event, _: &Context<'_>) -> Flow<usize> {
        match event {
            Event::Paste(text) => Flow::Done(text.len()),
            _ => Flow::Continue,
        }
    }

    fn render(&self, _: &Context<'_>) -> View {
        View::default()
    }
}

#[test]
fn a_paste_is_cut_at_the_cap_on_a_character_boundary() {
    // Two-byte characters, so the cap falls inside one.
    let text = "é".repeat(MAX_PASTE / 2 + 7) + "x";
    let script = Script::new().event(Event::Paste(text));
    let (outcome, _) = headless::run(PasteLength, script, 20, 3);
    let length = outcome.unwrap().value().unwrap();
    assert!(length <= MAX_PASTE && length >= MAX_PASTE - 1, "{length}");
    assert_eq!(length % 2, 0);
}
