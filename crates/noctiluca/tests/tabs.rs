//! A tab's worker over several pages of the browser: what it reads of one
//! page is never taken for another's.

use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use noctiluca::__private::tab::{Command, Tab, Update};
use noctiluca::__private::testing::FakeEngine;

/// The next update `pick` takes, within ten seconds.
fn next<T>(updates: &mpsc::Receiver<Update>, what: &str, pick: impl Fn(Update) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50))
            && let Some(found) = pick(update)
        {
            return found;
        }
    }
}

#[test]
fn two_tabs_at_one_address_are_two_documents() {
    // Two pages of the browser at the same address give the same
    // snapshot, root node and all. The second is still another document:
    // it is published, under a number of its own, so nothing kept for
    // the first (a scroll position, a picture, a binding) is used on it.
    let engine =
        FakeEngine::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"))
            .unwrap();
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("second.html".into()));
    let first = next(&updates, "the first page", |u| match u {
        Update::Page(page) if page.url.ends_with("second.html") => Some(page),
        _ => None,
    });
    let shown = tab.send(Command::TabShow {
        from: 1,
        tab: 2,
        url: "second.html".into(),
    });
    next(&updates, "the tab shown", |u| match u {
        Update::Done(id, result) if id == shown => {
            result.unwrap();
            Some(())
        }
        _ => None,
    });
    let second = next(&updates, "the second tab's page", |u| match u {
        Update::Page(page) => Some(page),
        _ => None,
    });
    assert_eq!(second.url, first.url);
    assert_ne!(second.document, first.document);
    // And back: the first tab's page is a document of its own again.
    let back = tab.send(Command::TabShow {
        from: 2,
        tab: 1,
        url: "second.html".into(),
    });
    next(&updates, "the first tab shown", |u| match u {
        Update::Done(id, result) if id == back => {
            result.unwrap();
            Some(())
        }
        _ => None,
    });
    let again = next(&updates, "the first tab's page", |u| match u {
        Update::Page(page) => Some(page),
        _ => None,
    });
    assert_ne!(again.document, second.document);
    assert_ne!(again.document, first.document);
}
