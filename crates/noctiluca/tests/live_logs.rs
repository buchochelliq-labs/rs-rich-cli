//! Live logs against a real browser: new entries come through the live
//! ping without a new snapshot, a sent message reads back, and a log
//! built from `<ul aria-live>` reads as one built from `<div role=log>`.
//! Runs only when `RICH_EMBED_CHROME` names a browser (as a normal user:
//! Chrome keeps its sandbox on); without it each test says it skipped.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use noctiluca::__private::engine::{
    Engine, EngineEvent, Format, Frame, HistoryStep, LiveRead, NodeId, PageAction, PageSnapshot,
    Rect, TabId,
};
use noctiluca::__private::layout::{Line, Marks, project};
use noctiluca::__private::tab::{Command, Intent, Tab, Update};
use noctiluca::__private::url::file_url;
use noctiluca::cdp::{ChromeBackend, ChromeOptions};
use noctiluca::model::{Entry, Page, Role};
use rich_embed::{DevTools, PageState};
use serde_json::json;

/// What the tab asked of the engine, in order: each turn of its loop (it
/// looks at the engine's state once a turn), each live ping it took, and
/// each live read, with the text of the entries it brought.
#[derive(Clone, Debug, PartialEq)]
enum Call {
    Turn,
    Ping,
    ReadLive(String),
    Snapshot,
    Changed,
}

fn chrome() -> Option<PathBuf> {
    let binary = std::env::var_os("RICH_EMBED_CHROME");
    if binary.is_none() {
        eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
    }
    binary.map(PathBuf::from)
}

fn fixture(name: &str) -> String {
    let (file, query) = name.split_once('?').unwrap_or((name, ""));
    let url = file_url(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(file),
    )
    .unwrap();
    if query.is_empty() {
        url
    } else {
        format!("{url}?{query}")
    }
}

/// The Chrome backend, counting its full snapshots and noting the calls
/// above.
struct Counting {
    inner: ChromeBackend,
    snapshots: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl noctiluca::__private::Sealed for Counting {}
impl Engine for Counting {
    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        self.inner.resize(columns, rows)
    }
    fn open(&mut self, tab: TabId, url: &str) -> io::Result<()> {
        self.inner.open(tab, url)
    }
    fn history(&mut self, tab: TabId, step: HistoryStep) -> io::Result<()> {
        self.inner.history(tab, step)
    }
    fn state(&self, tab: TabId) -> PageState {
        self.calls.lock().unwrap().push(Call::Turn);
        self.inner.state(tab)
    }
    fn snapshot(&mut self, tab: TabId) -> io::Result<PageSnapshot> {
        self.snapshots.fetch_add(1, Ordering::SeqCst);
        self.calls.lock().unwrap().push(Call::Snapshot);
        self.inner.snapshot(tab)
    }
    fn capture(&mut self, tab: TabId, region: Rect, format: Format) -> io::Result<Frame> {
        self.inner.capture(tab, region, format)
    }
    fn act(&mut self, tab: TabId, action: &PageAction) -> io::Result<()> {
        self.inner.act(tab, action)
    }
    fn read_live(&mut self, tab: TabId, node: NodeId, full: bool) -> io::Result<LiveRead> {
        let read = self.inner.read_live(tab, node, full);
        let fresh = read.as_ref().map_or(String::new(), |r| {
            r.fresh.iter().map(|(_, runs)| runs.to_string()).collect()
        });
        self.calls.lock().unwrap().push(Call::ReadLive(fresh));
        read
    }
    fn appended(&mut self, tab: TabId) -> io::Result<Vec<NodeId>> {
        self.inner.appended(tab)
    }
    fn events(&mut self) -> Vec<EngineEvent> {
        let events = self.inner.events();
        let mut calls = self.calls.lock().unwrap();
        for event in &events {
            if *event == EngineEvent::Live {
                calls.push(Call::Ping);
            }
            if *event == EngineEvent::Changed {
                calls.push(Call::Changed);
            }
        }
        events
    }
}

struct Live {
    tab: Tab,
    updates: Receiver<Update>,
    page: Option<Arc<Page>>,
    devtools: DevTools,
    snapshots: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Live {
    fn start(binary: PathBuf) -> Live {
        let inner = ChromeBackend::start(ChromeOptions::new(100, 40).binary(binary)).unwrap();
        let devtools = noctiluca::__private::devtools(&inner).clone();
        let snapshots = Arc::new(AtomicUsize::new(0));
        let calls = Arc::default();
        let engine = Counting {
            inner,
            snapshots: snapshots.clone(),
            calls: Arc::clone(&calls),
        };
        let (send, updates) = mpsc::channel();
        let tab = Tab::spawn(Box::new(engine), move |u| {
            let _ = send.send(u);
        });
        Live {
            tab,
            updates,
            page: None,
            devtools,
            snapshots,
            calls,
        }
    }

    /// Wait up to `limit` for a page that `ok` accepts.
    fn wait_for(
        &mut self,
        what: &str,
        limit: Duration,
        ok: impl Fn(&Page) -> bool,
    ) -> Option<Arc<Page>> {
        let start = Instant::now();
        loop {
            if let Some(page) = &self.page
                && ok(page)
            {
                return Some(page.clone());
            }
            if start.elapsed() > limit {
                eprintln!("timed out waiting for {what}");
                return None;
            }
            if let Ok(Update::Page(page)) = self.updates.recv_timeout(Duration::from_millis(5)) {
                self.page = Some(page);
            }
        }
    }

    fn wait(&mut self, what: &str, ok: impl Fn(&Page) -> bool) -> Arc<Page> {
        self.wait_for(what, Duration::from_secs(30), ok)
            .unwrap_or_else(|| panic!("timed out waiting for {what}"))
    }

    fn open(&mut self, name: &str) -> Arc<Page> {
        let url = fixture(name);
        self.tab.send(Command::Open(url.clone()));
        let file = url.split('?').next().unwrap().to_string();
        self.wait(name, |p| {
            p.url.starts_with(&file) && p.logs.first().is_some_and(|l| !l.entries.is_empty())
        })
    }

    /// Run `script` in the page's own world, as the page's script would.
    fn page_script(&self, script: &str) {
        self.devtools
            .call(
                "Runtime.evaluate",
                json!({"expression": script}),
                Duration::from_secs(10),
            )
            .unwrap();
    }
}

fn entries(page: &Page) -> Vec<String> {
    page.logs[0].entries.iter().map(Entry::text).collect()
}

/// How many turns of the tab's loop began between the live ping and the
/// live read that first brought `words`' entry, posted when the calls were
/// `from` long; why not, when no live read after a ping brought it or a
/// full reading came first.
fn how_it_came(calls: &[Call], from: usize, words: &str) -> Result<usize, String> {
    let read = from
        + calls[from..]
            .iter()
            .position(|c| matches!(c, Call::ReadLive(fresh) if fresh.contains(words)))
            .ok_or("no live read brought it")?;
    if calls[from..read].contains(&Call::Snapshot) {
        return Err("a full reading came before it".into());
    }
    let ping = from
        + calls[from..read]
            .iter()
            .rposition(|c| *c == Call::Ping)
            .ok_or("it was read with no ping")?;
    Ok(calls[ping..read]
        .iter()
        .filter(|c| **c == Call::Turn)
        .count())
}

impl Live {
    /// Wait until the tab has no reading due, so a ping is answered by a
    /// live read alone: the new document's settling over, every change
    /// the page pinged for read, two turns of the loop since the last
    /// reading, and no ping waiting for its read. A loaded machine takes
    /// longer to get there, not a different way.
    fn quiet(&mut self, opened: Instant) {
        use noctiluca::__private::tab::{SETTLE_MAX, SETTLE_STEP};
        let settled = opened + SETTLE_MAX + SETTLE_STEP;
        loop {
            while let Ok(update) = self.updates.try_recv() {
                if let Update::Page(p) = update {
                    self.page = Some(p);
                }
            }
            let quiet = {
                let calls = self.calls.lock().unwrap();
                let last = |call: &Call| calls.iter().rposition(|c| c == call);
                let snapshot = last(&Call::Snapshot);
                let read = calls.iter().rposition(|c| matches!(c, Call::ReadLive(_)));
                let turns = calls[snapshot.map_or(0, |s| s + 1)..]
                    .iter()
                    .filter(|c| **c == Call::Turn)
                    .count();
                Instant::now() >= settled
                    && last(&Call::Changed) < snapshot
                    && last(&Call::Ping) < read
                    && turns >= 2
            };
            if quiet {
                return;
            }
            assert!(
                opened.elapsed() < Duration::from_secs(60),
                "the readings never settled"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

#[test]
fn new_entries_come_within_the_budget_without_a_full_read() {
    // The budget: the isolated world's 50 ms debounce, then the tab reads
    // the log at the turn it sees the ping or the next (the ping can come
    // after the turn's look), one 25 ms tick at most, and that read alone
    // brings the entry. The debounce is Chrome's; the tab's part is
    // counted in its turns, not timed: on a loaded machine every call of
    // Chrome's is slow, and the entries came in 0.1 to 0.65 s.
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let opened = Instant::now();
    let page = live.open("stream-with-log.html?quiet");
    assert_eq!(page.logs[0].label, "Chat messages");
    assert_eq!(entries(&page).len(), 6);
    // The page's video beside the chat says it changed whenever it
    // loops or, on a loaded machine, stalls and plays on: a change of the
    // page's within the isolated world's 50 ms of a post makes its ping a
    // plain one, and the entry comes with the page's next reading. Paused,
    // only the log changes.
    live.page_script("document.querySelector('video').pause()");
    for k in 0..5 {
        // Let the readings before it end (load, settling, stills, the
        // pause, the last entry's pictures).
        live.quiet(opened);
        let words = format!("budget check {k}");
        let from = live.calls.lock().unwrap().len();
        live.page_script(&format!("post('dee', '#ffd700', '{words} :glow:', true)"));
        let page = live.wait(&words, |p| entries(p).iter().any(|e| e.contains(&words)));
        let came = how_it_came(&live.calls.lock().unwrap(), from, &words);
        assert!(
            came.as_ref().is_ok_and(|turns| *turns <= 1),
            "{words}: {came:?}"
        );
        let last = page.logs[0].entries.last().unwrap();
        assert_eq!(last.text(), format!("moderator dee: {words} :glow:"));
        // The author keeps the colour the page gave it.
        assert!(
            last.runs
                .iter()
                .any(|r| r.text == "dee" && r.color.as_deref() == Some("rgb(255, 215, 0)"))
        );
        assert!(last.runs.iter().any(|r| {
            r.picture
                .as_ref()
                .is_some_and(|p| p.alt == ":glow:" && !p.decorative)
        }));
        // Nor after it: the entry, its pictures and all, took no full
        // reading.
        live.quiet(opened);
        assert!(
            !live.calls.lock().unwrap()[from..].contains(&Call::Snapshot),
            "a live entry must not take a full snapshot"
        );
    }
}

#[test]
fn the_pages_own_timer_fills_the_log_and_it_projects_its_tail() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("stream-with-log.html");
    // The timer posts every 1.5 s; more at once, as a busy chat does.
    live.page_script("for (let i = 0; i < 30; i++) next()");
    let page = live.wait("the timer's entries", |p| entries(p).len() >= 37);
    let newest = entries(&page).last().unwrap().clone();
    let lines: Vec<String> = project(&page, 100, (8.0, 18.0), &Marks::default())
        .lines
        .iter()
        .map(Line::plain)
        .collect();
    let tail = newest.split(": ").last().unwrap();
    assert!(
        lines.iter().any(|l| l.contains(tail)),
        "{newest:?} not in {lines:#?}"
    );
    // The first entries scrolled out of the log's box.
    assert!(!lines.iter().any(|l| l.contains("#1 ") || l.ends_with("#1")));
}

#[test]
fn a_sent_message_reads_back() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("stream-with-log.html?quiet");
    let field = page
        .controls
        .iter()
        .find(|c| c.role == Role::TextBox && c.name == "Send a message")
        .unwrap()
        .clone();
    live.tab.send(Command::Act {
        binding: field.binding(&page),
        intent: Intent::SetValue {
            value: "hello from the terminal".into(),
            base: None,
        },
    });
    let page = live.wait("the typed value", |p| {
        p.controls
            .iter()
            .any(|c| c.value.as_deref() == Some("hello from the terminal"))
    });
    let send = page
        .controls
        .iter()
        .find(|c| c.role == Role::Button && c.name == "Send")
        .unwrap();
    live.tab.send(Command::Act {
        binding: send.binding(&page),
        intent: Intent::Click,
    });
    let page = live.wait("the message in the log", |p| {
        entries(p)
            .last()
            .is_some_and(|e| e == "you: hello from the terminal")
    });
    let mine = page.logs[0].entries.last().unwrap();
    assert_eq!(mine.runs[0].color.as_deref(), Some("rgb(53, 208, 255)"));
}

#[test]
fn a_list_log_and_a_div_log_read_the_same_live() {
    let Some(binary) = chrome() else { return };
    let mut projections = Vec::new();
    for name in ["log-ul.html", "log-div.html"] {
        let mut live = Live::start(binary.clone());
        live.open(name);
        live.page_script("post('cy', 'appended live')");
        let page = live.wait("the appended entry", |p| {
            entries(p).last().is_some_and(|e| e == "cy: appended live")
        });
        projections.push((
            entries(&page),
            project(&page, 100, (8.0, 18.0), &Marks::default()).lines,
        ));
    }
    assert_eq!(projections[0].0, projections[1].0);
    assert_eq!(projections[0].1, projections[1].1);
}

#[test]
fn a_scroll_box_the_page_appends_to_is_a_log_too() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let url = fixture("echo.html");
    live.tab.send(Command::Open(url.clone()));
    live.wait("the page", |p| p.url == url);
    let opened = Instant::now();
    // A plain scroll box, no ARIA: the page appends rows to it.
    live.page_script(
        "const box = document.createElement('div'); box.id = 'feed'; \
         box.style.cssText = 'height: 72px; overflow-y: auto'; document.body.append(box); \
         window.add = t => { const r = document.createElement('div'); r.textContent = t; box.append(r); }; \
         add('row one'); add('row two');",
    );
    live.page_script("add('row three')");
    let page = live.wait("the scroll box as a log", |p| {
        p.logs
            .iter()
            .any(|l| l.entries.iter().any(|e| e.text() == "row three"))
    });
    let log = page.logs.iter().find(|l| !l.entries.is_empty()).unwrap();
    assert_eq!(log.kind, noctiluca::model::LogKind::Appended);
    // Let the readings finish: the new document's settling (watched for
    // up to SETTLE_MAX) and those the new box set off, until a second
    // passes with none.
    let settled = opened + noctiluca::__private::tab::SETTLE_MAX + Duration::from_millis(250);
    let mut before = live.snapshots.load(Ordering::SeqCst);
    let mut quiet_since = Instant::now();
    while Instant::now() < settled || quiet_since.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(50));
        let now = live.snapshots.load(Ordering::SeqCst);
        if now != before {
            (before, quiet_since) = (now, Instant::now());
        }
        assert!(
            opened.elapsed() < Duration::from_secs(15),
            "the readings never settled"
        );
    }
    live.page_script("add('row four')");
    live.wait("row four", |p| {
        p.logs
            .iter()
            .any(|l| l.entries.iter().any(|e| e.text() == "row four"))
    });
    assert_eq!(live.snapshots.load(Ordering::SeqCst), before);
}

#[test]
fn a_link_added_to_a_log_is_bound_like_any_control() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("log-div.html");
    live.page_script(
        "const row = document.createElement('div'); \
         const a = document.createElement('a'); a.href = '#later'; a.textContent = 'read later'; \
         row.append('cy: ', a); document.getElementById('log').append(row)",
    );
    // A log with controls is read from a snapshot, so the link is a
    // control with its binding, and its run says which.
    let page = live.wait("the bound link", |p| {
        p.logs[0].entries.iter().any(|e| {
            e.runs
                .iter()
                .any(|r| r.text.contains("read later") && r.control.is_some())
        })
    });
    assert!(page.controls.iter().any(|c| c.name == "read later"));
}

#[test]
fn a_wrapped_chat_keeps_taking_new_lines_as_it_grows_and_rerenders() {
    // #891: the messages sit in a list beside a greeting inside the log,
    // and the list is rendered again with new nodes. Each message is an
    // entry of its own, and the newest keep coming past the size where
    // the whole list, read as one entry, was cut short.
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    let page = live.open("chat-wrapped.html?quiet");
    assert_eq!(entries(&page).len(), 12, "{:#?}", entries(&page));
    assert!(entries(&page)[11].contains("message number 12"));
    for round in 0..4 {
        live.page_script(&format!(
            "for (let i = 0; i < 40; i++) post('round {round} line ' + i + ' of the harbour chat'); \
             if ({round} % 2) rerender();"
        ));
        let words = format!("round {round} line 39 of");
        let page = live.wait(&words, |p| {
            entries(p).last().is_some_and(|e| e.contains(&words))
        });
        assert!(entries(&page).len() > 40, "{:#?}", entries(&page));
    }
}

#[test]
fn a_paused_log_holds_its_lines_while_it_grows() {
    // #892: `{` on a followed log holds the lines that were showing and
    // moves up through earlier entries; new entries do not blank it.
    use noctiluca::__private::layout::{LogScroll, scroll_log};
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("chat-wrapped.html?quiet");
    live.page_script("for (let i = 0; i < 30; i++) post('early ' + i)");
    let page = live.wait("30 more", |p| {
        entries(p).last().is_some_and(|e| e.contains("early 29"))
    });
    let log = &page.logs[0];
    let rows = 15;
    let paused = scroll_log(log, LogScroll::Follow, -(rows as isize / 2));
    let LogScroll::Paused(key) = paused else {
        panic!("not paused: {paused:?}")
    };
    let mut marks = Marks::default();
    marks.logs.insert(log.node, paused);
    let shown = |page: &Page, marks: &Marks| -> Vec<String> {
        noctiluca::__private::layout::log_lines(&page.logs[0], 50, rows, page, marks)
            .iter()
            .map(Line::plain)
            .collect()
    };
    let before = shown(&page, &marks);
    assert!(
        before.iter().all(|l| !l.trim().is_empty()),
        "blank rows when paused: {before:#?}"
    );
    live.page_script("for (let i = 0; i < 10; i++) post('later ' + i)");
    let grown = live.wait("10 more", |p| {
        entries(p).last().is_some_and(|e| e.contains("later 9"))
    });
    assert!(grown.logs[0].entries.iter().any(|e| e.key == key));
    assert_eq!(shown(&grown, &marks), before, "the paused lines moved");
}

#[test]
fn a_chat_keeps_taking_lines_when_a_pinned_box_comes_beside_its_list() {
    // #891: a pinned box of many lines comes beside a long list of
    // messages. The counts that found the list as the entry box no longer
    // do, and the whole list read as one entry, cut at its oldest lines:
    // new lines stopped. The entry box found stays the list.
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("chat-wrapped.html?quiet");
    live.page_script("for (let i = 0; i < 120; i++) post('warm ' + i + ' of the harbour chat')");
    live.wait("120 lines", |p| {
        entries(p).last().is_some_and(|e| e.contains("warm 119"))
    });
    live.page_script("pin(40)");
    for round in 0..3 {
        live.page_script(&format!(
            "for (let i = 0; i < 40; i++) post('pinned round {round} line ' + i + ' of the chat')"
        ));
        let words = format!("pinned round {round} line 39 of");
        let page = live.wait(&words, |p| {
            entries(p).last().is_some_and(|e| e.contains(&words))
        });
        assert!(entries(&page).len() > 100, "{:#?}", entries(&page));
    }
}

#[test]
fn a_paused_log_holds_its_lines_while_the_page_drops_them() {
    // #892: paused, the chat drops its oldest lines past the page's 150,
    // the paused one among them: the lines that were showing stay.
    // (A list rendered anew while paused: `hold_log`'s and the app's
    // tests.)
    use noctiluca::__private::layout::{LogScroll, scroll_log};
    let Some(binary) = chrome() else { return };
    let mut live = Live::start(binary);
    live.open("chat-wrapped.html?quiet");
    live.page_script("for (let i = 0; i < 30; i++) post('early ' + i)");
    let page = live.wait("30 more", |p| {
        entries(p).last().is_some_and(|e| e.contains("early 29"))
    });
    let rows = 15;
    let state = scroll_log(&page.logs[0], LogScroll::Follow, -(rows as isize / 2));
    let shown = |page: &Page, state: LogScroll| -> Vec<String> {
        let mut marks = Marks::default();
        marks.logs.insert(page.logs[0].node, state);
        noctiluca::__private::layout::log_lines(&page.logs[0], 50, rows, page, &marks)
            .iter()
            .map(Line::plain)
            .collect()
    };
    let before = shown(&page, state);
    // A busy chat, read as it goes: 160 lines in eight bursts.
    for burst in 0..8 {
        live.page_script(&format!(
            "for (let i = 0; i < 20; i++) post('later {burst} ' + i)"
        ));
        let words = format!("later {burst} 19");
        let grown = live.wait(&words, |p| {
            entries(p).last().is_some_and(|e| e.contains(&words))
        });
        assert_eq!(shown(&grown, state), before, "the paused lines moved");
    }
}
