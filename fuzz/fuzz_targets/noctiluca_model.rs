//! Noctiluca's page model from a snapshot (#961 item 17): a page's
//! `{"dom": …, "ax": …}` (`DOMSnapshot.captureSnapshot` and the
//! accessibility tree, as Chrome sends them) read into the model, plain and
//! with its source relationships, then its text, `--dump json` and the
//! control socket's snapshot of it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use noctiluca::__private::adapt::Adapt;
use noctiluca::__private::control;
use noctiluca::__private::engine::PageSnapshot;
use noctiluca::dump::{Format, dump};
use noctiluca::model::{Revisions, build, build_source};
use rich_fuzz::{MAX_PARSE_INPUT, take_byte, text};

fuzz_target!(|data: &[u8]| {
    let (width, data) = take_byte(data);
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text(data, MAX_PARSE_INPUT)) else {
        return;
    };
    let snapshot = PageSnapshot {
        dom: value.get("dom").cloned().unwrap_or_default(),
        ax: value.get("ax").cloned().unwrap_or_default(),
    };
    let page = build(&snapshot, &mut Revisions::new());
    let _ = page.text();
    let _ = dump(&page, Format::Json);
    let _ = dump(&page, Format::Ax);
    let _ = control::snapshot(
        &page,
        width & 1 == 1,
        20 + u16::from(width),
        Adapt::default(),
    );
    let _ = build_source(&snapshot, &mut Revisions::new());
});
