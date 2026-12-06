//! `Send` and `Sync` of rs-rich-record's public types, asserted at compile
//! time (#956 item 21), as the other crates' are. Losing either on a type
//! listed here is a breaking change, so it fails this test's build rather
//! than passing unnoticed. Every public type is both: the PTY session,
//! which is `Send` only (it holds the PTY's master), is not public.

#![allow(dead_code)]

fn send_sync<T: Send + Sync>() {}

#[test]
fn the_emulator_and_snapshots_are_send_and_sync() {
    use rich_record::screen::{Cell, Tile};
    use rich_record::terminal::{
        Cursor, KeyboardFlags, MouseEncoding, MouseMode, Screen, ScreenCell, ScreenColor, Terminal,
    };
    use rich_record::{Packed, Snapshot, Theme};
    send_sync::<Terminal>();
    send_sync::<Screen<'static>>();
    send_sync::<ScreenCell<'static>>();
    send_sync::<ScreenColor>();
    send_sync::<Cursor>();
    send_sync::<MouseMode>();
    send_sync::<MouseEncoding>();
    send_sync::<KeyboardFlags>();
    send_sync::<Snapshot>();
    send_sync::<Packed>();
    send_sync::<Theme>();
    send_sync::<Cell>();
    send_sync::<Tile>();
}

#[cfg(feature = "render")]
#[test]
fn rendering_is_send_and_sync() {
    use rich_record::render::{FontError, Fonts, Look, PngError};
    send_sync::<Fonts>();
    send_sync::<FontError>();
    send_sync::<Look>();
    send_sync::<PngError>();
}

#[cfg(feature = "record")]
#[test]
fn the_recorder_is_send_and_sync() {
    use rich_record::audio::{Audio, StreamProblem};
    use rich_record::keyboard::{KeyEvent, Press};
    use rich_record::record::{Availability, Purpose, Requirement, SkipReason};
    use rich_record::session::{Timeline, TimelineEvent};
    use rich_record::tape::{
        Button, Key, Mask, Modifiable, Mouse, MouseAction, ParseErrorKind, Pattern, PatternError,
        Shell, Step,
    };
    use rich_record::{
        Format, Formats, Options, Output, ParseError, Problem, Provenance, RecordError, Recording,
        Skipped, Tape, Warning, WriteError, WriteOptions, Written,
    };
    send_sync::<Tape>();
    send_sync::<Step>();
    send_sync::<Key>();
    send_sync::<Modifiable>();
    send_sync::<Button>();
    send_sync::<MouseAction>();
    send_sync::<Mouse>();
    send_sync::<Shell>();
    send_sync::<Pattern>();
    send_sync::<Mask>();
    send_sync::<PatternError>();
    send_sync::<ParseError>();
    send_sync::<ParseErrorKind>();
    send_sync::<Warning>();
    send_sync::<Format>();
    send_sync::<Formats>();
    send_sync::<Output>();
    send_sync::<Options>();
    send_sync::<WriteOptions>();
    send_sync::<Provenance>();
    send_sync::<Recording>();
    send_sync::<Written>();
    send_sync::<Skipped>();
    send_sync::<SkipReason>();
    send_sync::<Problem>();
    send_sync::<RecordError>();
    send_sync::<WriteError>();
    send_sync::<Requirement>();
    send_sync::<Availability>();
    send_sync::<Purpose>();
    send_sync::<Timeline>();
    send_sync::<TimelineEvent>();
    send_sync::<Audio>();
    send_sync::<StreamProblem>();
    send_sync::<KeyEvent>();
    send_sync::<Press>();
}
