//! The tab against a real browser and the fixture pages. Runs only when
//! `RICH_EMBED_CHROME` names a Chrome or Chromium binary, as
//! rs-rich-embed's own browser tests do; without it each test says it
//! skipped and passes. The browser keeps its sandbox on, so these run as
//! a normal user (CI runs them as one; as root Chrome refuses to start).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use noctiluca::__private::engine::{
    EngineEvent, Format, Frame, HistoryStep, LiveRead, Metrics, NodeId, PageAction, Playback, Rect,
    TabId,
};
use noctiluca::__private::tab::{Command, Intent, Refusal, Tab, Update};
use noctiluca::__private::url::file_url;
use noctiluca::cdp::{ChromeBackend, ChromeOptions};
use noctiluca::model::{BlockKind, Check, Page, Role};

fn chrome() -> Option<PathBuf> {
    let binary = std::env::var_os("RICH_EMBED_CHROME");
    if binary.is_none() {
        eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
    }
    binary.map(PathBuf::from)
}

fn fixture(name: &str) -> String {
    file_url(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

struct Live {
    tab: Tab,
    updates: Receiver<Update>,
    page: Option<Arc<Page>>,
    done: Vec<(u64, Result<(), Refusal>)>,
    notices: Vec<String>,
}

impl Live {
    fn start(binary: PathBuf) -> Live {
        let backend = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
        let (send, updates) = mpsc::channel();
        let tab = Tab::spawn(Box::new(backend), move |u| {
            let _ = send.send(u);
        });
        Live {
            tab,
            updates,
            page: None,
            done: Vec::new(),
            notices: Vec::new(),
        }
    }

    /// Wait up to 30 s for a page that `ok` accepts.
    fn wait(&mut self, what: &str, ok: impl Fn(&Page) -> bool) -> Arc<Page> {
        let start = Instant::now();
        loop {
            if let Some(page) = &self.page
                && ok(page)
            {
                return page.clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "timed out waiting for {what}: {:?}",
                self.page.as_ref().map(|p| (p.url.clone(), p.text()))
            );
            match self.updates.recv_timeout(Duration::from_millis(100)) {
                Ok(Update::Page(page)) => self.page = Some(page),
                Ok(Update::Done(id, result)) => self.done.push((id, result)),
                Ok(Update::Notice(text)) => self.notices.push(text),
                _ => {}
            }
        }
    }

    fn result(&mut self, id: u64) -> Result<(), Refusal> {
        let start = Instant::now();
        loop {
            if let Some(at) = self.done.iter().position(|(n, _)| *n == id) {
                return self.done.remove(at).1;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "no answer to {id}"
            );
            match self.updates.recv_timeout(Duration::from_millis(100)) {
                Ok(Update::Page(page)) => self.page = Some(page),
                Ok(Update::Done(n, result)) => self.done.push((n, result)),
                Ok(Update::Notice(text)) => self.notices.push(text),
                _ => {}
            }
        }
    }

    fn open(&mut self, name: &str) -> Arc<Page> {
        let url = fixture(name);
        self.tab.send(Command::Open(url.clone()));
        self.wait(name, |p| p.url == url && !p.blocks.is_empty())
    }

    /// Opens a fixture and waits until its text holds `text`.
    fn wait_open(&mut self, name: &str, text: &str) -> Arc<Page> {
        let url = fixture(name);
        self.tab.send(Command::Open(url.clone()));
        self.wait(name, |p| {
            p.url == url && p.blocks.iter().any(|b| b.text().contains(text))
        })
    }

    /// Opens a fixture with a form, and waits for its controls too: a page
    /// can arrive with its text before its controls.
    fn open_form(&mut self, name: &str) -> Arc<Page> {
        let url = fixture(name);
        self.tab.send(Command::Open(url.clone()));
        self.wait(name, |p| p.url == url && !p.controls.is_empty())
    }
}

#[test]
fn a_page_reads_links_follow_and_history_returns() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("reader.html");
    assert_eq!(page.title, "Reader fixture");
    assert_eq!(page.blocks[0].kind, BlockKind::Heading(1));
    assert!(!page.text().contains("Hidden by"));
    // The image gets a still of Chrome's own pixels.
    let page = live.wait("a still", |p| {
        p.media.first().is_some_and(|m| m.still.is_some())
    });
    assert!(
        page.media[0]
            .still
            .as_ref()
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    // Follow the first link by its binding, as a hint does.
    let link = page.controls.iter().find(|c| c.role == Role::Link).unwrap();
    let id = live.tab.send(Command::Act {
        binding: link.binding(&page),
        intent: Intent::Click,
    });
    assert_eq!(live.result(id), Ok(()));
    let second = fixture("second.html");
    live.wait("the second page", |p| {
        p.url == second && p.title == "Second page"
    });
    live.tab.send(Command::History(HistoryStep::Back));
    let start = fixture("reader.html");
    live.wait("back", |p| p.url == start);
    live.tab.send(Command::History(HistoryStep::Forward));
    live.wait("forward", |p| p.url == second);
}

#[test]
fn a_form_fills_submits_and_its_echo_reads_back() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open_form("form.html");
    let by_name = |page: &Page, name: &str| {
        page.controls
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .unwrap()
    };
    let name = by_name(&page, "Name");
    let id = live.tab.send(Command::Act {
        binding: name.binding(&page),
        intent: Intent::SetValue {
            value: "Grace Hopper".into(),
            base: Some("Ada".into()),
        },
    });
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("the typed name", |p| {
        by_name(p, "Name").value.as_deref() == Some("Grace Hopper")
    });
    let news = by_name(&page, "Send news");
    let id = live.tab.send(Command::Act {
        binding: news.binding(&page),
        intent: Intent::Click,
    });
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("ticked", |p| {
        by_name(p, "Send news").checked == Some(Check::On)
    });
    // A select's option by key: the third, whose value differs from the
    // first two's shared one; the disabled one is refused.
    let mirror = by_name(&page, "Mirror");
    let off = mirror.options[1].key;
    let id = live.tab.send(Command::Act {
        binding: mirror.binding(&page),
        intent: Intent::Select { option: off },
    });
    assert!(matches!(live.result(id), Err(Refusal::Unavailable(_))));
    let second = mirror.options[2].key;
    let id = live.tab.send(Command::Act {
        binding: mirror.binding(&page),
        intent: Intent::Select { option: second },
    });
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("chosen", |p| {
        by_name(p, "Mirror").value.as_deref() == Some("Second mirror")
    });
    // The password is typed, and still never read.
    let secret = by_name(&page, "Secret");
    let id = live.tab.send(Command::Act {
        binding: secret.binding(&page),
        intent: Intent::SetValue {
            value: "s3cret".into(),
            base: None,
        },
    });
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("still masked", |p| by_name(p, "Secret").value.is_none());
    assert!(!format!("{page:?}").contains("s3cret"));
    // A disabled button refuses, and nothing is sent.
    let off = by_name(&page, "Unavailable");
    let id = live.tab.send(Command::Act {
        binding: off.binding(&page),
        intent: Intent::Click,
    });
    assert!(matches!(live.result(id), Err(Refusal::Unavailable(_))));
    let send = by_name(&page, "Send");
    let id = live.tab.send(Command::Act {
        binding: send.binding(&page),
        intent: Intent::Click,
    });
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("the echo", |p| {
        p.title == "Echo" && p.text().contains("Query: name=")
    });
    let echo = page.text();
    assert!(echo.contains("name=Grace Hopper"), "{echo}");
    assert!(echo.contains("news=yes"), "{echo}");
    assert!(echo.contains("mirror=same2"), "{echo}");
    assert!(echo.contains("size=l"), "{echo}");
}

#[test]
fn a_value_the_page_sets_without_an_event_is_seen_and_conflicts() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open_form("form.html");
    // A page can arrive mid-load without its controls, so waits look up
    // with `value` and only a settled page unwraps.
    let control = |page: &Page, name: &str| page.controls.iter().find(|c| c.name == name).cloned();
    let find = |page: &Page, name: &str| control(page, name).unwrap();
    let value = |page: &Page, name: &str| control(page, name).and_then(|c| c.value);
    // `open_form` returns once any control has arrived; the button is the
    // form's last, so wait for it too.
    let page = live.wait("the remote button", |p| {
        control(p, "Schedule remote update").is_some()
    });
    let remote = find(&page, "Schedule remote update");
    let id = live.tab.send(Command::Act {
        binding: remote.binding(&page),
        intent: Intent::Click,
    });
    assert_eq!(live.result(id), Ok(()));
    // The page sets the value 300 ms later with no event; the isolated
    // world's sample pings, and the model follows.
    let page = live.wait("the remote value", |p| {
        value(p, "Name").as_deref() == Some("remote value")
    });
    // An edit based on the old value is a conflict, and is not applied.
    let name = find(&page, "Name");
    let id = live.tab.send(Command::Act {
        binding: name.binding(&page),
        intent: Intent::SetValue {
            value: "mine".into(),
            base: Some("Ada".into()),
        },
    });
    assert_eq!(
        live.result(id),
        Err(Refusal::Conflict {
            remote: "remote value".into()
        })
    );
    live.tab.send(Command::Refresh);
    let page = live.wait("unchanged", |p| {
        value(p, "Name").as_deref() == Some("remote value")
    });
    assert_eq!(find(&page, "Name").value.as_deref(), Some("remote value"));
}

#[test]
fn a_role_and_name_activate_the_right_element_or_say_why_not() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("reader.html");
    let id = live.tab.send(Command::Activate {
        role: "link".into(),
        name: "The second page".into(),
        nth: 0,
    });
    assert_eq!(live.result(id), Ok(()));
    let second = fixture("second.html");
    live.wait("followed", |p| p.url == second);
    let id = live.tab.send(Command::Activate {
        role: "button".into(),
        name: "Next page".into(),
        nth: 0,
    });
    assert_eq!(
        live.result(id),
        Err(Refusal::Unavailable(
            "No button named \"Next page\" on this page.".into()
        ))
    );
}

#[test]
fn escape_sequences_in_a_page_reach_nothing() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("inject.html");
    let all = format!("{page:?}");
    for bad in ["\\u{1b}", "\\u{9b}", "\\u{7f}", "\\u{202e}", "\\u{7}"] {
        assert!(!all.contains(bad), "{bad} reached the model");
    }
}

/// Find's places from the browser: a phrase is found where inline markup
/// splits it between text nodes, and where the source breaks its line;
/// not across two paragraphs.
#[test]
fn find_text_finds_a_phrase_that_markup_splits() {
    use noctiluca::__private::engine::{Engine, TabId};
    let Some(binary) = chrome() else { return };
    let mut engine = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
    engine.open(TabId(0), &fixture("find-split.html")).unwrap();
    let start = Instant::now();
    let places = loop {
        let places = engine
            .find_text(TabId(0), "Hello World")
            .unwrap_or_default();
        if places.len() >= 4 || start.elapsed() > Duration::from_secs(10) {
            break places;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(places.len(), 4, "{places:?}");
    for (rect, text) in &places {
        assert_eq!(text, "hello world");
        assert!(rect.width > 0.0 && rect.height > 0.0, "{rect:?}");
    }
    // Top to bottom: one in each of the first two paragraphs, two in the
    // third.
    assert!(places[0].0.y < places[1].0.y && places[1].0.y < places[2].0.y);
    assert!(places[3].0.x > places[2].0.x || places[3].0.y > places[2].0.y);
}

/// What is searched for stays out of the page's reach: the search runs in
/// the isolated world, with methods of its own.
#[test]
fn find_text_does_not_run_the_pages_own_methods() {
    use noctiluca::__private::engine::{Engine, TabId};
    let Some(binary) = chrome() else { return };
    let mut engine = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
    engine.open(TabId(0), &fixture("find-own.html")).unwrap();
    let start = Instant::now();
    let places = loop {
        let places = engine
            .find_text(TabId(0), "Hello World")
            .unwrap_or_default();
        if !places.is_empty() || start.elapsed() > Duration::from_secs(10) {
            break places;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(places.len(), 1, "{places:?}");
    let seen = noctiluca::__private::devtools(&engine)
        .call(
            "Runtime.evaluate",
            serde_json::json!({"expression": "JSON.stringify(window.seen)"}),
            Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(seen["result"]["value"], "[]");
}

/// A page that asks with a script dialog goes on at once, told no; one
/// that opens a window gets none. Both are said, their text cleaned.
#[test]
fn a_dialog_and_a_window_are_answered_and_said() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open_form("asks.html");
    let click = |live: &mut Live, name: &str| {
        let page = live.page.clone().unwrap();
        let button = page.controls.iter().find(|c| c.name == name).unwrap();
        live.tab.send(Command::Act {
            binding: button.binding(&page),
            intent: Intent::Click,
        })
    };
    let asked = click(&mut live, "Ask");
    assert_eq!(live.result(asked), Ok(()));
    live.wait("the answer", |p| p.text().contains("It said false"));
    let opened = click(&mut live, "Window");
    assert_eq!(live.result(opened), Ok(()));
    live.wait("the window", |p| p.text().contains("It opened"));
    assert_eq!(live.notices.len(), 2, "{:?}", live.notices);
    assert_eq!(
        live.notices[0],
        "The page asks (dismissed): \u{201c}Go [b]on[/b]?\u{201d}"
    );
    assert!(
        live.notices[1].starts_with("The page tried to open a window: not opened · file:///"),
        "{}",
        live.notices[1]
    );
}

#[test]
fn the_isolated_world_pings_when_the_page_changes() {
    use noctiluca::__private::engine::{Engine, EngineEvent, TabId};
    let Some(binary) = chrome() else { return };
    let mut engine = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
    engine.open(TabId(0), &fixture("second.html")).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    engine.events();
    // A change the page makes itself, with no event of ours.
    noctiluca::__private::devtools(&engine)
        .call(
            "Runtime.evaluate",
            serde_json::json!({"expression": "document.body.append('more')"}),
            Duration::from_secs(10),
        )
        .unwrap();
    let start = Instant::now();
    while !engine.events().contains(&EngineEvent::Changed) {
        assert!(start.elapsed() < Duration::from_secs(5), "no change ping");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An infinite feed loads more when the page is scrolled to its end: by a
/// turn of the wheel, as a user scrolls, and by the jump the reader's view
/// asks for near the end of what was read. Each read happens on the
/// page's change ping.
#[test]
fn an_infinite_feed_loads_more_when_scrolled_to_its_end() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("feed.html");
    assert!(page.text().contains("Post 20"), "{}", page.text());
    assert!(!page.text().contains("Post 21"), "{}", page.text());
    // The wheel, a screen at a time, until the sentinel shows.
    let start = Instant::now();
    while !live
        .page
        .as_ref()
        .is_some_and(|p| p.text().contains("Post 40"))
    {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the wheel loaded nothing"
        );
        live.tab.send(Command::Wheel(720.0));
        live.wait("a reading", |_| true);
        std::thread::sleep(Duration::from_millis(200));
        while let Ok(update) = live.updates.try_recv() {
            if let Update::Page(page) = update {
                live.page = Some(page);
            }
        }
    }
    // The view's ask near the end: Chrome goes to its bottom, and the
    // feed grows again.
    let id = live.tab.send(Command::LoadMore);
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("forty more", |p| p.text().contains("Post 60"));
    assert!(page.height > 60.0 * 76.0, "{}", page.height);
}

/// A lazy image far below the fold has no still until Chrome's scroll
/// brings it near and it loads; then it gets one.
#[test]
fn a_lazy_image_loads_and_gets_its_still_when_scrolled_near() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("lazy.html");
    let image = page.media.first().map(|m| m.node);
    std::thread::sleep(Duration::from_secs(1));
    while let Ok(update) = live.updates.try_recv() {
        if let Update::Page(page) = update {
            live.page = Some(page);
        }
    }
    let page = live.page.clone().unwrap();
    assert!(
        page.media.iter().all(|m| m.still.is_none()),
        "a still before the image loaded"
    );
    let id = live.tab.send(Command::Scroll(7800.0));
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("the lazy image's still", |p| {
        p.media.iter().any(|m| m.still.is_some())
    });
    if let Some(node) = image {
        assert!(
            page.media
                .iter()
                .any(|m| m.node == node && m.still.is_some())
        );
    }
}

/// A page that gives a picture its source only when the browser's
/// viewport reaches it (an IntersectionObserver): the pictures the view
/// shows under the browser's fold load once the tab is told of them, the
/// browser stays where it was, and one that fails or never gets a source
/// is left as it is.
#[test]
fn pictures_in_view_under_the_browsers_fold_load_without_a_scroll() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("lazy-shelf.html");
    let of = |page: &Page, alt: &str| {
        page.media
            .iter()
            .find(|m| m.alt == alt)
            .unwrap_or_else(|| panic!("no picture {alt:?}"))
            .clone()
    };
    // What the browser's own viewport holds loads by itself.
    let page = live.wait("the first shelf's stills", |p| {
        of(p, "Anemone at low tide").still.is_some() && of(p, "Crab under a ledge").still.is_some()
    });
    std::thread::sleep(Duration::from_secs(1));
    while let Ok(update) = live.updates.try_recv() {
        if let Update::Page(page) = update {
            live.page = Some(page);
        }
    }
    let waiting = ["Starfish, five arms", "Urchin spines", "Sea hare grazing"];
    for alt in waiting {
        let page = live.page.clone().unwrap();
        assert!(of(&page, alt).still.is_none(), "{alt} loaded by itself");
    }
    // The view shows the third shelf, under the browser's fold.
    let id = live.tab.send(Command::Pictures(
        waiting.iter().map(|alt| of(&page, alt).node).collect(),
    ));
    assert_eq!(live.result(id), Ok(()));
    let page = live.wait("the shelf under the fold", |p| {
        of(p, "Starfish, five arms").picture.is_some() && of(p, "Urchin spines").empty
    });
    // The one the page never gives a source has none, and is not empty:
    // its box, as before.
    let hare = of(&page, "Sea hare grazing");
    assert!(hare.still.is_none() && !hare.empty);
    // The browser was put back: the last shelf, which only a scroll
    // further down shows it, has no source yet.
    std::thread::sleep(Duration::from_secs(4));
    while let Ok(update) = live.updates.try_recv() {
        if let Update::Page(page) = update {
            live.page = Some(page);
        }
    }
    let page = live.page.clone().unwrap();
    assert!(of(&page, "The harbour wall").still.is_none());
    assert!(of(&page, "Sea hare grazing").still.is_none());
}

/// The projection of `page` at the live browser's 100 columns, as text.
fn projected(page: &Page) -> Vec<String> {
    use noctiluca::__private::layout::{Line, Marks, projection};
    projection(page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect()
}

#[test]
fn a_narrowed_grid_items_picture_caption_shows_in_full() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("caption-grid.html");
    // The `Image:` caption is the `captions` rule's, off by default; with
    // it off, the picture's alt text is one row in its box.
    let lines: Vec<String> = {
        use noctiluca::__private::adapt::{Adapt, Rule};
        use noctiluca::__private::layout::{Line, Marks, projection};
        let marks = Marks {
            adapt: Adapt::default().with(Rule::Captions, true),
            ..Marks::default()
        };
        projection(&page, 100, (8.0, 18.0), &marks)
            .iter()
            .map(Line::plain)
            .collect()
    };
    let text = lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(text.contains("come on along the sea wall"), "{lines:#?}");
}

#[test]
fn visually_hidden_hints_are_not_read() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.wait_open("hidden-text.html", "Night Swim");
    let all: String = page.blocks.iter().map(|b| b.text() + "\n").collect();
    assert!(!all.contains("Right Arrow"), "{all}");
    assert!(all.contains("Search channels"), "{all}");
}

#[test]
fn a_playing_video_partly_outside_the_applied_viewport_keeps_delivering_changed_pixels() {
    use noctiluca::__private::engine::{Engine, TabId};
    use noctiluca::model::MediaKind;
    use std::collections::HashSet;
    use std::hash::{Hash, Hasher};
    let Some(binary) = chrome() else { return };
    // A 40x24 adapted projection uses an 80x19 source viewport. The fixture's
    // video is taller than that viewport, while remaining visible in the TUI.
    let mut backend = ChromeBackend::start(ChromeOptions::new(80, 19).binary(binary)).unwrap();
    let metrics = backend.metrics(TabId(0)).unwrap();
    let devtools = noctiluca::__private::devtools(&backend).clone();
    let cast = devtools.listen(&["Page.screencastFrame"]);
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(backend), move |update| {
        let _ = send.send(update);
    });
    let url = std::env::var("NOCTILUCA_FIXTURE_HTTP")
        .map(|base| format!("{base}/stream-with-log.html"))
        .unwrap_or_else(|_| fixture("stream-with-log.html"));
    tab.send(Command::Open(url));
    let hash = |bytes: &[u8]| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hash);
        hash.finish()
    };
    let mut node = None;
    let mut source = None;
    let mut frames = HashSet::new();
    let mut casts = HashSet::new();
    let mut cast_count = 0;
    let mut cast_meta = None;
    let mut clocks = HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        match updates.recv_timeout(Duration::from_millis(10)) {
            Ok(Update::Page(page)) => {
                if let Some(video) = page.media.iter().find(|m| m.kind == MediaKind::Video) {
                    source = Some(video.rect);
                    if let Some(playback) = video.playback {
                        clocks.insert((playback.time * 100.0) as u64);
                    }
                    if node != Some(video.node) {
                        node = Some(video.node);
                        tab.send(Command::Regions {
                            on_screen: vec![video.node],
                            intervals: Vec::new(),
                            scale: 1.0,
                        });
                    }
                }
            }
            Ok(Update::Frame(frame)) if Some(frame.node) == node => {
                frames.insert(hash(frame.pixels.rgb()));
            }
            _ => {}
        }
        while let Ok(event) = cast.try_recv() {
            cast_count += 1;
            cast_meta.get_or_insert(event.params["metadata"].clone());
            if let Some(data) = event.params["data"].as_str() {
                casts.insert(hash(data.as_bytes()));
            }
        }
    }
    let source = source.expect("fixture video model");
    eprintln!(
        "partial-video: viewport={metrics:?} source={source:?} raw_casts={cast_count} distinct_casts={} delivered_pixel_hashes={} clock_samples={} metadata={cast_meta:?}",
        casts.len(),
        frames.len(),
        clocks.len()
    );
    assert!(source.y < metrics.viewport_height && source.bottom() > metrics.viewport_height);
    assert!(
        cast_count > 3 && casts.len() > 1,
        "Chrome did not supply changing frames"
    );
    assert!(clocks.len() > 1, "source playback did not advance");
    assert!(
        frames.len() > 1,
        "partly visible video never delivered changed pixels"
    );
}

#[test]
fn an_empty_slot_takes_one_row() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.wait_open("gaps.html", "After the spacer");
    let lines = projected(&page);
    let at = |t: &str| lines.iter().position(|l| l.contains(t)).unwrap();
    assert!(at("The first story") <= at("Open menu") + 3, "{lines:#?}");
}

#[test]
fn inline_svg_drawings_get_pictures() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("svg-logo.html");
    live.wait("the drawings' pictures", |p| {
        let svg: Vec<_> = p
            .media
            .iter()
            .filter(|m| m.kind == noctiluca::model::MediaKind::Svg)
            .collect();
        svg.len() == 2 && svg.iter().all(|m| m.picture.is_some())
    });
}

#[test]
fn a_header_a_script_moves_with_no_dom_change_is_read_where_it_settles() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("settle.html");
    live.wait("the header in its own rows", |p| {
        p.blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Heading(_)))
            .is_some_and(|b| b.rect.y < 40.0)
    });
}

#[test]
fn a_pages_own_background_is_read() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("no-background.html");
    assert_eq!(page.background, None);
    let page = live.open("with-background.html");
    assert_eq!(page.background.as_deref(), Some("rgb(255, 250, 230)"));
}

#[test]
fn a_shelf_that_scrolls_sideways_is_not_a_live_log() {
    // product-grid.html's "Customers also viewed" is a list that scrolls
    // sideways; the parser appends its items as it builds the page. It is
    // not a chat: its items stay where Chrome put them, side by side.
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.wait_open("product-grid.html", "Customers also viewed");
    assert!(page.logs.is_empty(), "{:#?}", page.logs);
    let shelf: Vec<_> = page
        .media
        .iter()
        .filter(|m| m.rect.height < 120.0 && m.rect.width > 100.0)
        .collect();
    assert_eq!(shelf.len(), 6, "{:#?}", page.media);
    assert!(shelf.windows(2).all(|w| w[0].rect.y == w[1].rect.y));
}

#[test]
fn a_sticky_header_is_pinned_and_a_fixed_banner_docked() {
    use noctiluca::__private::layout::{Line, Marks, project};
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let plain = |lines: &[Line]| lines.iter().map(Line::plain).collect::<Vec<_>>().join("\n");
    let page = live.wait_open("search-results.html", "Tide tables for today");
    let projection = project(&page, 100, (8.0, 18.0), &Marks::default());
    let pinned = projection.pinned.as_ref().map(|p| plain(&p.lines));
    assert!(
        pinned
            .as_deref()
            .is_some_and(|p| p.contains("Search [tide tables_]")),
        "{pinned:?}"
    );
    assert!(!plain(&projection.lines).contains("tide tables ▾"));
    let page = live.wait_open("overlays.html", "Following 1,204 channels");
    let projection = project(&page, 100, (8.0, 18.0), &Marks::default());
    let docked = projection.docked.as_ref().map(|p| plain(&p.lines));
    assert!(
        docked
            .as_deref()
            .is_some_and(|p| p.contains("Join the Streams")),
        "{docked:?}"
    );
    let lines = plain(&projection.lines);
    assert!(!lines.contains("An error occurred"), "{lines}");
    assert_eq!(projection.overlays.len(), 3, "{lines}");
}

#[test]
fn model_captures_require_current_document_and_applied_viewport_but_standalone_capture_remains_valid()
 {
    use noctiluca::__private::engine::{Engine, Format, Rect, TabId};
    let Some(binary) = chrome() else { return };
    let mut backend = ChromeBackend::start(ChromeOptions::new(80, 24).binary(binary)).unwrap();
    let region = Rect::new(0.0, 0.0, 32.0, 32.0);
    let wait_loaded = |backend: &mut ChromeBackend, url: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = backend.state(TabId(0));
            if state.url == url && !state.loading {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "navigation did not finish: {state:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let read_model = |backend: &mut ChromeBackend| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while backend.snapshot(TabId(0)).is_err() {
            assert!(
                Instant::now() < deadline,
                "scope-aware snapshot did not become ready"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let first = fixture("second.html");
    backend.open(TabId(0), &first).unwrap();
    wait_loaded(&mut backend, &first);
    assert!(
        backend
            .capture_model(TabId(0), region, Format::Png)
            .is_err(),
        "no model has been published"
    );
    let standalone = backend.capture(TabId(0), region, Format::Png).unwrap();
    assert!(image::load_from_memory(&standalone.bytes).is_ok());
    read_model(&mut backend);
    assert!(backend.capture_model(TabId(0), region, Format::Png).is_ok());
    backend.resize(40, 24).unwrap();
    assert!(
        backend
            .capture_model(TabId(0), region, Format::Png)
            .is_err(),
        "old model survived viewport revision"
    );
    read_model(&mut backend);
    assert!(
        backend
            .capture_model(TabId(0), region, Format::Jpeg)
            .is_ok()
    );
    let second = fixture("reader.html");
    backend.open(TabId(0), &second).unwrap();
    wait_loaded(&mut backend, &second);
    assert!(
        backend
            .capture_model(TabId(0), region, Format::Png)
            .is_err(),
        "A model captured B pixels"
    );
    assert!(backend.capture(TabId(0), region, Format::Png).is_ok());
    read_model(&mut backend);
    assert!(backend.capture_model(TabId(0), region, Format::Png).is_ok());
}

#[test]
fn a_hung_page_holds_the_tabs_periodic_calls_only_for_the_short_wait() {
    use noctiluca::__private::engine::{Engine, TabId};
    use noctiluca::cdp::PERIODIC;
    let Some(binary) = chrome() else { return };
    let mut backend = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
    let page = fixture("hang.html");
    backend.open(TabId(0), &page).unwrap();
    // Read once it loaded, then ask its script to start its endless loop.
    // The page hangs only when asked: a hang on its own timer could begin
    // before a slow first read finished, and every read after it fails.
    let start = Instant::now();
    while backend.snapshot(TabId(0)).is_err() {
        assert!(start.elapsed() < Duration::from_secs(30), "never read");
        std::thread::sleep(Duration::from_millis(50));
    }
    let hang = format!("{page}#hang");
    backend.open(TabId(0), &hang).unwrap();
    let start = Instant::now();
    while backend.state(TabId(0)).url != hang {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "never asked to hang"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(1));
    // Chrome's view, as the tab looks at it while a video plays: it fails
    // within the short wait, not the thirty seconds a call may take.
    let asked = Instant::now();
    let answer = backend.playback(TabId(0), 1);
    let waited = asked.elapsed();
    assert!(answer.is_err());
    // Held until the short wait ran out: the page did hang.
    assert!(waited >= PERIODIC / 2, "the page did not hang: {waited:?}");
    assert!(waited <= PERIODIC + Duration::from_secs(1), "{waited:?}");
    let asked = Instant::now();
    let _ = backend.metrics(TabId(0));
    assert!(asked.elapsed() <= PERIODIC + Duration::from_secs(1));
}

/// What the tab asked of its engine, in order: the calls that take a
/// still, the frames it took, each turn of its loop, and the readings out
/// on its reader's thread. One list over both threads, so its order is
/// the order they happened in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    /// A turn of the tab's loop began (it looks at the engine's state once
    /// a turn).
    Turn,
    /// A screencast frame taken.
    Frame,
    /// A still: the image-ready check, its wake, the file read, Chrome's
    /// pixels of its box.
    Ready,
    Wake,
    FileRead,
    Capture,
    /// A reading began and ended on the reader's thread.
    ReadOn,
    ReadOff,
}

type Calls = Arc<std::sync::Mutex<Vec<Call>>>;

fn note(calls: &Calls, call: Call) {
    calls.lock().unwrap().push(call);
}

/// Chrome, with the calls above noted.
struct Watched {
    inner: ChromeBackend,
    calls: Calls,
}

struct WatchedReader {
    inner: Box<dyn noctiluca::__private::engine::PageReader>,
    calls: Calls,
}

impl noctiluca::__private::engine::PageReader for WatchedReader {
    fn snapshot(&mut self) -> std::io::Result<noctiluca::__private::engine::PageSnapshot> {
        note(&self.calls, Call::ReadOn);
        let read = self.inner.snapshot();
        note(&self.calls, Call::ReadOff);
        read
    }
    fn playback(
        &mut self,
        node: noctiluca::__private::engine::NodeId,
    ) -> std::io::Result<noctiluca::__private::engine::Playback> {
        self.inner.playback(node)
    }
}

impl noctiluca::__private::Sealed for Watched {}
impl noctiluca::__private::engine::Engine for Watched {
    fn resize(&mut self, columns: u16, rows: u16) -> std::io::Result<()> {
        self.inner.resize(columns, rows)
    }
    fn open(&mut self, tab: TabId, url: &str) -> std::io::Result<()> {
        self.inner.open(tab, url)
    }
    fn new_tab(&mut self, url: &str) -> std::io::Result<TabId> {
        self.inner.new_tab(url)
    }
    fn close_tab(&mut self, tab: TabId) -> std::io::Result<()> {
        self.inner.close_tab(tab)
    }
    fn history(&mut self, tab: TabId, step: HistoryStep) -> std::io::Result<()> {
        self.inner.history(tab, step)
    }
    fn state(&self, tab: TabId) -> rich_embed::PageState {
        note(&self.calls, Call::Turn);
        self.inner.state(tab)
    }
    fn snapshot(
        &mut self,
        tab: TabId,
    ) -> std::io::Result<noctiluca::__private::engine::PageSnapshot> {
        self.inner.snapshot(tab)
    }
    fn reader(&mut self, tab: TabId) -> Option<Box<dyn noctiluca::__private::engine::PageReader>> {
        let inner = self.inner.reader(tab)?;
        Some(Box::new(WatchedReader {
            inner,
            calls: self.calls.clone(),
        }))
    }
    fn begin_read(&mut self, tab: TabId) -> std::io::Result<u64> {
        self.inner.begin_read(tab)
    }
    fn adopt_read(&mut self, tab: TabId, read: u64) -> bool {
        self.inner.adopt_read(tab, read)
    }
    fn capture(&mut self, tab: TabId, region: Rect, format: Format) -> std::io::Result<Frame> {
        self.inner.capture(tab, region, format)
    }
    fn capture_model(
        &mut self,
        tab: TabId,
        region: Rect,
        format: Format,
    ) -> std::io::Result<Frame> {
        // Stills are PNG; a video region's own capture is JPEG.
        if format == Format::Png {
            note(&self.calls, Call::Capture);
        }
        self.inner.capture_model(tab, region, format)
    }
    fn act(&mut self, tab: TabId, action: &PageAction) -> std::io::Result<()> {
        self.inner.act(tab, action)
    }
    fn playback(&mut self, tab: TabId, node: NodeId) -> std::io::Result<Playback> {
        self.inner.playback(tab, node)
    }
    fn resource(&mut self, tab: TabId, url: &str) -> std::io::Result<Vec<u8>> {
        note(&self.calls, Call::FileRead);
        self.inner.resource(tab, url)
    }
    fn tab_open(&mut self, url: &str) -> std::io::Result<u64> {
        self.inner.tab_open(url)
    }
    fn tab_switch(&mut self, page: u64) -> std::io::Result<()> {
        self.inner.tab_switch(page)
    }
    fn tab_close(&mut self, page: u64) -> std::io::Result<()> {
        self.inner.tab_close(page)
    }
    fn tab_front(&self) -> u64 {
        self.inner.tab_front()
    }
    fn optional_resources(&mut self) -> Option<noctiluca::__private::engine::ResourceReader> {
        self.inner.optional_resources()
    }
    fn image_ready(&mut self, tab: TabId, node: NodeId) -> std::io::Result<bool> {
        note(&self.calls, Call::Ready);
        self.inner.image_ready(tab, node)
    }
    fn metrics(&mut self, tab: TabId) -> std::io::Result<Metrics> {
        self.inner.metrics(tab)
    }
    fn set_screencast(&mut self, tab: TabId, on: bool) -> std::io::Result<()> {
        self.inner.set_screencast(tab, on)
    }
    fn set_screencast_scale(&mut self, tab: TabId, scale: f64) -> std::io::Result<()> {
        self.inner.set_screencast_scale(tab, scale)
    }
    fn set_device_scale(&mut self, tab: TabId, scale: f64) -> std::io::Result<()> {
        self.inner.set_device_scale(tab, scale)
    }
    fn wake_image(&mut self, tab: TabId, node: NodeId) -> std::io::Result<()> {
        note(&self.calls, Call::Wake);
        self.inner.wake_image(tab, node)
    }
    fn find_text(&mut self, tab: TabId, query: &str) -> std::io::Result<Vec<(Rect, String)>> {
        self.inner.find_text(tab, query)
    }
    fn set_screencast_lossless(&mut self, tab: TabId, lossless: bool) -> std::io::Result<()> {
        self.inner.set_screencast_lossless(tab, lossless)
    }
    fn set_screencast_area(&mut self, tab: TabId, area: Option<Rect>) -> std::io::Result<()> {
        self.inner.set_screencast_area(tab, area)
    }
    fn screencast_frame(&mut self, tab: TabId) -> Option<rich_embed::ScreencastFrame> {
        let frame = self.inner.screencast_frame(tab);
        if frame.is_some() {
            note(&self.calls, Call::Frame);
        }
        frame
    }
    fn can_play(&mut self, tab: TabId, types: &[&str]) -> std::io::Result<Vec<String>> {
        self.inner.can_play(tab, types)
    }
    fn product(&mut self, tab: TabId) -> String {
        self.inner.product(tab)
    }
    fn read_live(&mut self, tab: TabId, node: NodeId, full: bool) -> std::io::Result<LiveRead> {
        self.inner.read_live(tab, node, full)
    }
    fn appended(&mut self, tab: TabId) -> std::io::Result<Vec<NodeId>> {
        self.inner.appended(tab)
    }
    fn events(&mut self) -> Vec<EngineEvent> {
        self.inner.events()
    }
}

/// Where `calls` (from the first frame on) break what a cast video's
/// turns promise: a turn starts one still at most (the tab was given no
/// time for more), a capture never follows a file read in the same turn,
/// and no still is taken while a reading is out. Each still's calls held
/// the frames (Chrome paints none until the one it sent is taken).
fn broken_promises(calls: &[Call]) -> Vec<String> {
    let Some(first) = calls.iter().position(|c| *c == Call::Frame) else {
        return vec!["no frame was taken".into()];
    };
    let mut broken = Vec::new();
    let mut reading = false;
    let (mut starts, mut captures, mut read_file) = (0, 0, false);
    for (at, call) in calls.iter().enumerate().skip(first) {
        let still = matches!(
            call,
            Call::Ready | Call::Wake | Call::FileRead | Call::Capture
        );
        if still && reading {
            broken.push(format!("{call:?} at {at} while a reading was out"));
        }
        match call {
            Call::Turn => (starts, captures, read_file) = (0, 0, false),
            Call::ReadOn => reading = true,
            Call::ReadOff => reading = false,
            // A file read right after its image's ready check is that
            // image's still; otherwise (a poster, an SVG) it starts one.
            Call::Ready => starts += 1,
            Call::FileRead => {
                starts += usize::from(calls[at - 1] != Call::Ready);
                read_file = true;
            }
            Call::Capture => {
                captures += 1;
                if read_file {
                    broken.push(format!("a capture at {at} after a file read in its turn"));
                }
            }
            Call::Wake | Call::Frame => {}
        }
        if starts > 1 || captures > 1 {
            broken.push(format!("a second still at {at} in one turn"));
        }
    }
    broken
}

#[test]
fn a_video_beside_a_chat_that_brings_new_pictures_keeps_its_frames() {
    use noctiluca::model::MediaKind;
    let Some(binary) = chrome() else { return };
    // Each reading of the page finds pictures with no still yet, as a
    // busy chat's badges do. Their stills' calls ran on the tab's thread,
    // eight a turn, and the frames waited for them: 0.5 to 0.9 s gaps
    // here, 1 to 2.5 s on a busy live channel. A turn now takes no still
    // once its time for stills is out, none while a reading is out on the
    // reader's thread, and its captures share that time with its file
    // reads.
    //
    // What the turns did is checked, not the gaps' lengths: on a loaded
    // machine every call of Chrome's is slow, and so are the frames. The
    // tab is given no time for stills, so the one still a turn may take
    // is the same on a slow machine and a fast one.
    let calls = Calls::default();
    let backend = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
    let engine = Watched {
        inner: backend,
        calls: calls.clone(),
    };
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn_with_stills_time(Box::new(engine), Duration::ZERO, move |u| {
        let _ = send.send(u);
    });
    let mut live = Live {
        tab,
        updates,
        page: None,
        done: Vec::new(),
        notices: Vec::new(),
    };
    live.open("busy-pictures.html");
    let video = live
        .wait("the video", |p| {
            p.media
                .iter()
                .any(|m| m.kind == MediaKind::Video && m.playback.is_some_and(|b| !b.paused))
        })
        .media
        .iter()
        .find(|m| m.kind == MediaKind::Video)
        .unwrap()
        .node;
    live.tab.send(Command::Regions {
        on_screen: vec![video],
        intervals: Vec::new(),
        scale: 1.0,
    });
    // Until forty frames came and the chat's pictures got stills while
    // they did: the deadline only stops a test that hangs.
    let mut frames = 0;
    let mut stills = 0;
    let stills_while_cast = |calls: &Calls| {
        let calls = calls.lock().unwrap();
        let first = calls.iter().position(|c| *c == Call::Frame);
        first.map_or(0, |first| {
            calls[first..]
                .iter()
                .filter(|c| matches!(c, Call::FileRead | Call::Capture))
                .count()
        })
    };
    let start = Instant::now();
    while frames < 40 || stills == 0 || stills_while_cast(&calls) < 5 {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "frames={frames} stills={stills} stills_while_cast={}",
            stills_while_cast(&calls)
        );
        match live.updates.recv_timeout(Duration::from_millis(20)) {
            Ok(Update::Frame(frame)) if frame.node == video => frames += 1,
            Ok(Update::Page(page)) => {
                stills = stills.max(
                    page.media
                        .iter()
                        .filter(|m| m.kind != MediaKind::Video && m.still.is_some())
                        .count(),
                );
                live.page = Some(page);
            }
            _ => {}
        }
    }
    let calls = calls.lock().unwrap().clone();
    let broken = broken_promises(&calls);
    eprintln!(
        "busy-pictures: frames={frames} stills={stills} calls={} broken={}",
        calls.len(),
        broken.len()
    );
    assert!(broken.is_empty(), "the frames waited: {broken:#?}");
}

#[test]
fn rows_blank_beside_a_sticky_sidebar_collapse() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.wait_open("sidebar-gaps.html", "The last paragraph");
    let lines = projected(&page);
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    // The code's five lines take five rows, not their boxes' height: the
    // paragraph after them follows at most two rows on, beside the
    // sticky sidebar's picture.
    assert!(at("After the code") <= at("println!") + 2, "{lines:#?}");
    assert!(
        at("The last paragraph") <= at("max_by_key") + 2,
        "{lines:#?}"
    );
    // The sidebar's block links each take a line.
    assert!(at("Examples") > at("Syntax"), "{lines:#?}");
}

#[test]
fn a_buttons_wide_face_moves_the_trail_after_it_along_its_row() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.wait_open("crumbs.html", "after its header");
    let lines = projected(&page);
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    // `[Toggle sidebar]` needs more cells than its 34 px: the trail after
    // it keeps its row and its order, rather than its first links going
    // under the button.
    let row = &lines[at("[Toggle sidebar]")];
    let order: Vec<usize> = ["[Toggle sidebar]", "Web", "HTML", "Reference", "Elements"]
        .iter()
        .map(|t| row.find(t).unwrap_or_else(|| panic!("{t}: {lines:#?}")))
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{lines:#?}");
    // Links laid out as blocks each take a line.
    assert!(
        at("Rows") > at("Captions") && at("Cells") > at("Rows"),
        "{lines:#?}"
    );
}

#[test]
fn a_tab_in_the_background_keeps_its_text_and_its_scroll() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let name_of = |page: &Page| {
        page.controls
            .iter()
            .find(|c| c.name == "Name")
            .and_then(|c| c.value.clone())
    };
    // Where Chrome has the page scrolled: the next metrics update.
    fn scrolled(live: &mut Live, ask: Command) -> f64 {
        live.tab.send(ask);
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(30), "no metrics");
            match live.updates.recv_timeout(Duration::from_millis(100)) {
                Ok(Update::Metrics(m)) => return m.scroll_y,
                Ok(Update::Page(page)) => live.page = Some(page),
                Ok(Update::Done(id, result)) => live.done.push((id, result)),
                _ => {}
            }
        }
    }
    // Tab 0: a form, with a name typed into its field.
    let page = live.open_form("form.html");
    let field = page.controls.iter().find(|c| c.name == "Name").unwrap();
    let id = live.tab.send(Command::Act {
        binding: field.binding(&page),
        intent: Intent::SetValue {
            value: "Grace Hopper".into(),
            base: Some("Ada".into()),
        },
    });
    assert_eq!(live.result(id), Ok(()));
    live.wait("the typed name", |p| {
        name_of(p).as_deref() == Some("Grace Hopper")
    });
    // Tab 1: a tall page of its own, scrolled down.
    let tall = fixture("search-results.html");
    live.tab.send(Command::TabShow {
        from: 0,
        tab: 1,
        url: tall.clone(),
    });
    live.wait("the second tab's page", |p| {
        p.url == tall && p.text().contains("Tide tables for today")
    });
    let down = scrolled(&mut live, Command::Scroll(300.0));
    assert!(down > 100.0, "the page scrolled: {down}");
    // Back to tab 0: the page it had, not its address opened again. A
    // page opened again would hold the form's first value, "Ada".
    let form = fixture("form.html");
    live.tab.send(Command::TabShow {
        from: 1,
        tab: 0,
        url: form.clone(),
    });
    let page = live.wait("the first tab's page", |p| {
        p.url == form && !p.controls.is_empty()
    });
    assert_eq!(name_of(&page).as_deref(), Some("Grace Hopper"));
    // And tab 1 again: where it was left scrolled.
    live.tab.send(Command::TabShow {
        from: 0,
        tab: 1,
        url: tall.clone(),
    });
    live.wait("the second tab again", |p| p.url == tall);
    let kept = scrolled(&mut live, Command::Wheel(0.0));
    assert!(
        (kept - down).abs() < 2.0,
        "scrolled to {down}, back at {kept}"
    );
    // A closed tab's page ends, and the tab in front goes on working.
    live.tab.send(Command::TabClose(0));
    let again = scrolled(&mut live, Command::Scroll(0.0));
    assert!(again < 1.0, "{again}");
}

#[test]
fn two_tabs_at_one_address_are_two_documents() {
    // The same address in two tabs: Chrome numbers each page's nodes
    // from the same start, so the two documents have one address and one
    // root node. They are still two documents: what is kept for one (a
    // binding, a picture, a scroll position) is not used on the other.
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let name_of = |page: &Page| {
        page.controls
            .iter()
            .find(|c| c.name == "Name")
            .and_then(|c| c.value.clone())
    };
    let first = live.open_form("form.html");
    let field = first.controls.iter().find(|c| c.name == "Name").unwrap();
    let id = live.tab.send(Command::Act {
        binding: field.binding(&first),
        intent: Intent::SetValue {
            value: "Grace Hopper".into(),
            base: Some("Ada".into()),
        },
    });
    assert_eq!(live.result(id), Ok(()));
    let first = live.wait("the typed name", |p| {
        name_of(p).as_deref() == Some("Grace Hopper")
    });
    let form = fixture("form.html");
    live.tab.send(Command::TabShow {
        from: 0,
        tab: 1,
        url: form.clone(),
    });
    let second = live.wait("the second tab's form", |p| {
        p.url == form && name_of(p).as_deref() == Some("Ada")
    });
    assert_ne!(second.document, first.document);
    // A binding made on the first tab's field does nothing to the
    // second's: it is refused as stale.
    let field = first.controls.iter().find(|c| c.name == "Name").unwrap();
    let id = live.tab.send(Command::Act {
        binding: field.binding(&first),
        intent: Intent::SetValue {
            value: "Mixed".into(),
            base: Some("Grace Hopper".into()),
        },
    });
    assert!(live.result(id).is_err(), "a stale binding was taken");
    // Back on the first tab: its own text, and a document of its own.
    live.tab.send(Command::TabShow {
        from: 1,
        tab: 0,
        url: form.clone(),
    });
    let back = live.wait("the first tab's form", |p| {
        p.url == form && name_of(p).as_deref() == Some("Grace Hopper")
    });
    assert_ne!(back.document, second.document);
}

#[test]
fn a_new_tab_has_its_settings_before_its_page_loads() {
    // With scripts off, a page opened in a new tab runs none: the tab's
    // page is set up before it goes to the address, not while it loads.
    let Some(binary) = chrome() else { return };
    let backend =
        ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary).no_js(true)).unwrap();
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(backend), move |u| {
        let _ = send.send(u);
    });
    let mut live = Live {
        tab,
        updates,
        page: None,
        done: Vec::new(),
        notices: Vec::new(),
    };
    live.wait_open("reader.html", "Plankton");
    let url = fixture("script-title.html");
    live.tab.send(Command::TabShow {
        from: 0,
        tab: 1,
        url: url.clone(),
    });
    let page = live.wait("the new tab's page", |p| {
        p.url == url && p.text().contains("Static text")
    });
    assert_eq!(page.title, "As written");
}

/// What a tab's media did while another tab was in front.
struct Behind {
    /// How far the clock is, in seconds, from one that went on for the
    /// whole time between its two readings.
    went_on: f64,
    /// How far it is from one that stood still while its tab was behind.
    held: f64,
    /// Whether it says it is paused, back in front.
    paused: bool,
    /// Frames of it sent while its tab was behind, and after.
    frames_behind: usize,
    frames_after: usize,
}

/// Open the page at `stream`, with one looping `kind` of media, start it as
/// `start` says, put another tab in front and come back: what the media's
/// clock did meanwhile, and the frames sent of it.
///
/// The media loops, so its clock says how far it went only up to its
/// length. For a short one, the other tab stays in front for a whole
/// number of lengths and a half: a clock that stood still is then half a
/// length from one that went on, as far apart as the two can be.
fn media_behind(
    stream: String,
    kind: noctiluca::model::MediaKind,
    audio: bool,
    start: Option<noctiluca::__private::engine::MediaOp>,
) -> Option<Behind> {
    let binary = chrome()?;
    let options = ChromeOptions::new(80, 30).binary(binary).audio(audio);
    let backend = ChromeBackend::start(options).unwrap();
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(backend), move |update| {
        let _ = send.send(update);
    });
    tab.send(Command::Open(stream.clone()));
    // The media's node, its clock as last read (and when), and frames of
    // it seen.
    type Clock = Option<(f64, Option<f64>, bool, Instant)>;
    let mut node = None;
    let mut clock: Clock = None;
    let mut frames = 0usize;
    let pump = |until: Instant,
                node: &mut Option<i64>,
                clock: &mut Clock,
                frames: &mut usize,
                url: &str| {
        while Instant::now() < until {
            match updates.recv_timeout(Duration::from_millis(10)) {
                Ok(Update::Page(page)) if page.url == url => {
                    if let Some(media) = page.media.iter().find(|m| m.kind == kind) {
                        if let Some(p) = media.playback {
                            *clock = Some((p.time, p.duration, p.paused, Instant::now()));
                        }
                        if *node != Some(media.node) {
                            *node = Some(media.node);
                            if let Some(op) = start {
                                tab.send(Command::Media {
                                    document: page.document,
                                    node: media.node,
                                    op,
                                });
                            }
                            tab.send(Command::Regions {
                                on_screen: vec![media.node],
                                intervals: Vec::new(),
                                scale: 1.0,
                            });
                        }
                    }
                }
                Ok(Update::Frame(frame)) if Some(frame.node) == *node => *frames += 1,
                _ => {}
            }
        }
    };
    pump(
        Instant::now() + Duration::from_secs(6),
        &mut node,
        &mut clock,
        &mut frames,
        &stream,
    );
    let (before, duration, paused, read_before) = clock.expect("the playback was read");
    assert!(!paused, "the fixture's media plays");
    let length = duration.filter(|d| *d > 0.0).expect("the media's length");
    let away_for = Duration::from_secs_f64(if length >= 20.0 {
        5.0
    } else {
        ((5.0 / length).ceil() + 0.5) * length
    });
    let frames_before = frames;
    // Another tab in front.
    let other = fixture("reader.html");
    tab.send(Command::TabShow {
        from: 0,
        tab: 1,
        url: other.clone(),
    });
    let left = Instant::now();
    // (Frames already on their way when the tab left do not count.)
    pump(
        left + Duration::from_secs(1),
        &mut node,
        &mut clock,
        &mut frames,
        &other,
    );
    frames = 0;
    pump(left + away_for, &mut node, &mut clock, &mut frames, &other);
    let frames_behind = frames;
    let away = left.elapsed().as_secs_f64();
    // Back.
    clock = None;
    frames = 0;
    tab.send(Command::TabShow {
        from: 1,
        tab: 0,
        url: stream.clone(),
    });
    pump(
        Instant::now() + Duration::from_secs(4),
        &mut node,
        &mut clock,
        &mut frames,
        &stream,
    );
    let (after, _, paused, read_after) = clock.expect("the playback was read again");
    let between = (read_after - read_before).as_secs_f64();
    // (Round the media's length: the nearer way.)
    let round = |seconds: f64| {
        let r = seconds.rem_euclid(length);
        r.min(length - r)
    };
    let went_on = round(after - before - between);
    let held = round(after - before - (between - away));
    eprintln!(
        "background-media {stream}: before={before:.2}s after={after:.2}s between={between:.2}s away={away:.2}s length={length} went_on={went_on:.2}s held={held:.2}s paused={paused} frames: {frames_before} before, {frames_behind} behind, {frames} after"
    );
    Some(Behind {
        went_on,
        held,
        paused,
        frames_behind,
        frames_after: frames,
    })
}

#[test]
fn a_silent_video_in_a_background_tab_is_held_and_not_drawn() {
    // A tab in the background is a page of its own, and Chrome holds a
    // video with no sound in a page that is not in front: its clock
    // stands while another tab is, and goes on when its tab is back. None
    // of its frames are sent meanwhile.
    use noctiluca::model::MediaKind;
    let Some(seen) = media_behind(
        fixture("stream-with-log.html"),
        MediaKind::Video,
        false,
        None,
    ) else {
        return;
    };
    assert_eq!(
        seen.frames_behind, 0,
        "frames of a video in a background tab"
    );
    assert!(!seen.paused, "the video plays again, back in front");
    assert!(
        seen.held < 1.0 && seen.held < seen.went_on,
        "the clock is {:.2} s from one held while behind, {:.2} s from one that went on",
        seen.held,
        seen.went_on
    );
    assert!(
        seen.frames_after > 0,
        "back in front, the video is drawn again"
    );
}

#[test]
fn sound_in_a_background_tab_plays_on() {
    // What can be heard is not held: a tone the user started goes on
    // while another tab is in front. The tone is a minute long, so its
    // clock does not come round during the test; it is written here.
    use noctiluca::__private::engine::MediaOp;
    use noctiluca::model::MediaKind;
    if chrome().is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("noctiluca-tone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // (A WAV file: 8-bit mono at 8 kHz, a 440 Hz sine.)
    let (rate, seconds) = (8000u32, 60u32);
    let samples = rate * seconds;
    let mut wav = Vec::with_capacity(44 + samples as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&samples.to_le_bytes());
    wav.extend((0..samples).map(|i| {
        let turn = f64::from(i) * 440.0 / f64::from(rate) * std::f64::consts::TAU;
        (128.0 + 40.0 * turn.sin()) as u8
    }));
    std::fs::write(dir.join("tone.wav"), wav).unwrap();
    let page = dir.join("tone.html");
    std::fs::write(
        &page,
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>A long tone</title>\
         <h1>A long tone</h1>\
         <audio controls loop aria-label=\"Test tone\" src=\"tone.wav\"></audio></html>",
    )
    .unwrap();
    let seen = media_behind(
        file_url(&page).unwrap(),
        MediaKind::Audio,
        true,
        Some(MediaOp::Play),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let seen = seen.expect("a Chrome to test with");
    assert!(!seen.paused, "the tone still plays");
    assert!(
        seen.went_on < 1.0 && seen.went_on < seen.held,
        "the clock is {:.2} s from one that went on, {:.2} s from one held while behind",
        seen.went_on,
        seen.held
    );
}

#[test]
fn a_rich_text_editor_and_an_editors_hidden_textarea_take_a_draft_and_post_nothing() {
    // rich-editor.html's box (contenteditable, no role) and
    // hidden-textarea.html's input (CodeMirror's, out of sight): each is
    // a field, and a value set in it is what the page then holds, with
    // the page where it was: nothing posted.
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    for name in ["rich-editor.html", "hidden-textarea.html"] {
        let page = live.open_form(name);
        let url = page.url.clone();
        let field = page
            .controls
            .iter()
            .find(|c| c.role.is_text() && c.name.is_empty() && !c.hover_only)
            .unwrap_or_else(|| panic!("{name}: no field in {:?}", page.controls))
            .clone();
        let id = live.tab.send(Command::Act {
            binding: field.binding(&page),
            intent: Intent::SetValue {
                value: "Use --nocapture".into(),
                base: field.value.clone(),
            },
        });
        assert_eq!(live.result(id), Ok(()), "{name}");
        let page = live.wait("the draft", |p| {
            p.control(field.node)
                .is_some_and(|c| c.value.as_deref() == Some("Use --nocapture"))
        });
        assert_eq!(page.url, url, "{name}: the page moved");
    }
}
