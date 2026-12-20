//! Deterministic projection baselines over saved Chrome snapshots. These do
//! not exercise terminal graphics placement or asynchronous browser reads.
use noctiluca::__private::layout::{Line, LogScroll, Marks, log_lines, scroll_log};
use noctiluca::__private::testing::snapshot_file;
use noctiluca::model::{Entry, Page, Revisions, Run, build};

fn page(name: &str) -> Page {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/snapshots/{name}.json"));
    build(&snapshot_file(&path).unwrap(), &mut Revisions::new())
}

fn lines(lines: &[Line]) -> Vec<String> {
    lines.iter().map(Line::plain).collect()
}

#[test]
fn chat_scrollback_survives_media_updates() {
    let mut page = page("stream-with-log");
    let log = &mut page.logs[0];
    log.entries = (1..=20)
        .map(|key| Entry {
            key,
            runs: vec![Run::plain(format!("message #{key}"))],
        })
        .collect();
    let paused = scroll_log(log, LogScroll::Follow, -5);
    let mut marks = Marks::default();
    marks.logs.insert(log.node, paused);
    let before = lines(&log_lines(&page.logs[0], 40, 4, &page, &marks));
    assert_eq!(
        before,
        ["message #12", "message #13", "message #14", "message #15"]
    );
    page.logs[0].entries.push(Entry {
        key: 21,
        runs: vec![Run::plain("new :glow: :glow:")],
    });
    if let Some(media) = page.media.first_mut() {
        media.revision += 1;
    }
    assert_eq!(
        lines(&log_lines(&page.logs[0], 40, 4, &page, &marks)),
        before
    );
}

// Gate resource delivery so navigation can be queued before the old image
// is handed to the independent decode worker.
struct GatedEngine {
    inner: noctiluca::__private::testing::FakeEngine,
    entered: std::sync::mpsc::SyncSender<()>,
    release: Option<std::sync::mpsc::Receiver<()>>,
    async_gate: bool,
    gated: bool,
}

impl noctiluca::__private::Sealed for GatedEngine {}
impl noctiluca::Engine for GatedEngine {
    fn resize(&mut self, c: u16, r: u16) -> std::io::Result<()> {
        self.inner.resize(c, r)
    }
    fn open(&mut self, t: noctiluca::__private::engine::TabId, u: &str) -> std::io::Result<()> {
        self.inner.open(t, u)
    }
    fn history(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        h: noctiluca::__private::engine::HistoryStep,
    ) -> std::io::Result<()> {
        self.inner.history(t, h)
    }
    fn state(&self, t: noctiluca::__private::engine::TabId) -> rich_embed::PageState {
        self.inner.state(t)
    }
    fn snapshot(
        &mut self,
        t: noctiluca::__private::engine::TabId,
    ) -> std::io::Result<noctiluca::__private::engine::PageSnapshot> {
        self.inner.snapshot(t)
    }
    fn capture(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        r: noctiluca::__private::engine::Rect,
        f: noctiluca::__private::engine::Format,
    ) -> std::io::Result<noctiluca::__private::engine::Frame> {
        self.inner.capture(t, r, f)
    }
    fn act(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        a: &noctiluca::__private::engine::PageAction,
    ) -> std::io::Result<()> {
        self.inner.act(t, a)
    }
    fn resource(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        u: &str,
    ) -> std::io::Result<Vec<u8>> {
        if !self.gated {
            self.gated = true;
            self.entered.send(()).unwrap();
            self.release
                .as_ref()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("resource gate released");
        }
        self.inner.resource(t, u)
    }
    fn optional_resources(&mut self) -> Option<noctiluca::__private::engine::ResourceReader> {
        if !self.async_gate {
            return None;
        }
        self.gated = true;
        let entered = self.entered.clone();
        let release = self.release.take().unwrap();
        let state = self.inner.state.clone();
        let mut first = true;
        Some(Box::new(move |url| {
            if first {
                first = false;
                entered.send(()).unwrap();
                release
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
            }
            state
                .lock()
                .unwrap()
                .resource(url)
                .ok_or_else(|| std::io::Error::other("no resource"))
        }))
    }
    fn image_ready(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        n: i64,
    ) -> std::io::Result<bool> {
        self.inner.image_ready(t, n)
    }
    fn events(&mut self) -> Vec<noctiluca::__private::engine::EngineEvent> {
        self.inner.events()
    }
}

#[test]
fn navigation_queued_during_resource_load_keeps_new_document() {
    use noctiluca::__private::tab::{Command, Tab, Update};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let engine =
        noctiluca::__private::testing::FakeEngine::from_dir(&root.join("snapshots")).unwrap();
    engine.state.lock().unwrap().resource_root = Some(root.join("fixtures"));
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let (tx, rx) = mpsc::channel();
    let tab = Tab::spawn(
        Box::new(GatedEngine {
            inner: engine,
            entered: entered_tx,
            release: Some(release_rx),
            async_gate: false,
            gated: false,
        }),
        move |u| {
            let _ = tx.send(u);
        },
    );
    tab.send(Command::Open("reader.html".into()));
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("old image requested");
    tab.send(Command::Open("echo.html".into()));
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut reached = false;
    while Instant::now() < deadline {
        if let Ok(Update::Page(p)) = rx.recv_timeout(Duration::from_millis(50))
            && p.url.contains("echo.html")
        {
            assert!(p.media.is_empty(), "new document has unexpected media");
            reached = true;
            break;
        }
    }
    assert!(reached, "new document was not published");
    // Allow the queued decoder job to publish or be discarded. This bounded
    // observation does not prove native graphics placement cleanup.
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        if let Ok(Update::Page(p)) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(p.url.contains("echo.html"), "old page returned: {}", p.url);
        }
    }
}

#[test]
fn media_lifecycle_matches_clean_render() {
    use noctiluca::__private::testing::FakeEngine;
    use noctiluca::app::{Options, app};
    use noctiluca::bookmarks::Bookmarks;
    use noctiluca::config::{Config, Images, View};
    use rich_intuituive::Driver;
    use std::time::{Duration, Instant};
    fn wait(driver: &mut Driver, predicate: impl Fn(&Driver) -> bool) {
        let start = Instant::now();
        loop {
            driver.settle();
            if predicate(driver) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{}",
                driver.screen().plain().join("\n")
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let engine = FakeEngine::from_dir(&root.join("snapshots")).unwrap();
    engine.state.lock().unwrap().resource_root = Some(root.join("fixtures"));
    let options = Options::default()
        .config(Config::default())
        .bookmarks(Bookmarks::default())
        .url("reader.html")
        .view(View::Projection)
        .images(Images::Ansi);
    let mut d = app(Box::new(engine), options).driver(80, 30);
    // The picture, in block characters (quadrants by default).
    let blocks = |d: &Driver| {
        d.screen().plain().iter().any(|line| {
            line.chars()
                .filter(|c| "▀▄█▌▐▘▝▖▗▚▞▙▛▜▟".contains(*c))
                .count()
                >= 5
        })
    };
    wait(&mut d, blocks);
    let baseline = d.screen().plain();
    d.press("f1");
    wait(&mut d, |d| {
        d.screen().plain().join("\n").contains("Actions")
    });
    d.press("esc");
    d.press("j j k k");
    d.resize(100, 35);
    d.settle();
    d.resize(80, 30);
    wait(&mut d, |d| d.screen().plain()[2..28] == baseline[2..28]);
    assert_eq!(&d.screen().plain()[2..28], &baseline[2..28]);
}

#[test]
fn slow_optional_inline_load_allows_text_and_navigation_before_completion() {
    use noctiluca::__private::tab::{Command, Tab, Update};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let engine =
        noctiluca::__private::testing::FakeEngine::from_dir(&root.join("snapshots")).unwrap();
    let (entered, started) = mpsc::sync_channel(1);
    let (release, gate) = mpsc::sync_channel(1);
    let (send, receive) = mpsc::channel();
    let tab = Tab::spawn(
        Box::new(GatedEngine {
            inner: engine,
            entered,
            release: Some(gate),
            gated: false,
            async_gate: true,
        }),
        move |u| {
            let _ = send.send(u);
        },
    );
    tab.send(Command::Open("stream-with-log.html".into()));
    started
        .recv_timeout(Duration::from_secs(2))
        .expect("optional read started");
    let until = Instant::now() + Duration::from_secs(2);
    let mut text = false;
    while Instant::now() < until {
        if let Ok(Update::Page(p)) = receive.recv_timeout(Duration::from_millis(20))
            && !p.logs.is_empty()
        {
            text = true;
            break;
        }
    }
    assert!(text, "useful text was held behind optional resource");
    tab.send(Command::Open("echo.html".into()));
    let until = Instant::now() + Duration::from_secs(2);
    let mut navigated = false;
    while Instant::now() < until {
        if let Ok(Update::Page(p)) = receive.recv_timeout(Duration::from_millis(20))
            && p.url.contains("echo.html")
        {
            navigated = true;
            break;
        }
    }
    release.send(()).unwrap();
    assert!(navigated, "navigation waited for optional resource");
}

// Deliberately implements only the original resource API. No optional_resources override.
struct LegacyEngine {
    inner: noctiluca::__private::testing::FakeEngine,
    entered: std::sync::mpsc::SyncSender<()>,
    release: Option<std::sync::mpsc::Receiver<()>>,
}
impl noctiluca::__private::Sealed for LegacyEngine {}
impl noctiluca::Engine for LegacyEngine {
    fn resize(&mut self, c: u16, r: u16) -> std::io::Result<()> {
        self.inner.resize(c, r)
    }
    fn open(&mut self, t: noctiluca::__private::engine::TabId, u: &str) -> std::io::Result<()> {
        self.inner.open(t, u)
    }
    fn history(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        h: noctiluca::__private::engine::HistoryStep,
    ) -> std::io::Result<()> {
        self.inner.history(t, h)
    }
    fn state(&self, t: noctiluca::__private::engine::TabId) -> rich_embed::PageState {
        self.inner.state(t)
    }
    fn snapshot(
        &mut self,
        t: noctiluca::__private::engine::TabId,
    ) -> std::io::Result<noctiluca::__private::engine::PageSnapshot> {
        self.inner.snapshot(t)
    }
    fn capture(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        r: noctiluca::__private::engine::Rect,
        f: noctiluca::__private::engine::Format,
    ) -> std::io::Result<noctiluca::__private::engine::Frame> {
        self.inner.capture(t, r, f)
    }
    fn act(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        a: &noctiluca::__private::engine::PageAction,
    ) -> std::io::Result<()> {
        self.inner.act(t, a)
    }
    fn events(&mut self) -> Vec<noctiluca::__private::engine::EngineEvent> {
        self.inner.events()
    }
    fn resource(
        &mut self,
        t: noctiluca::__private::engine::TabId,
        url: &str,
    ) -> std::io::Result<Vec<u8>> {
        assert_eq!(url, "https://legacy.example/emote.png");
        if let Some(release) = self.release.take() {
            self.entered.send(()).unwrap();
            release
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
        }
        self.inner.resource(t, url)
    }
}

#[test]
fn legacy_resource_only_engine_keeps_inline_pictures_after_publishing_text() {
    use noctiluca::{
        __private::engine::Rect,
        __private::testing::{FakeEngine, PageBuilder},
        app::{Options, app_with_presentation},
        bookmarks::Bookmarks,
        config::{Config, Images, View},
    };
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let engine = FakeEngine::from_dir(&root).unwrap();
    let mut page = PageBuilder::new("https://legacy.example/legacy.html", "Legacy", 800.0, 600.0);
    let log = page.element(
        page.body(),
        "DIV",
        &[("role", "log")],
        &[],
        Some(Rect::new(0.0, 0.0, 400.0, 90.0)),
    );
    let entry = page.element(log, "DIV", &[], &[], Some(Rect::new(0.0, 0.0, 400.0, 20.0)));
    page.text(
        entry,
        "Legacy useful text ",
        Rect::new(0.0, 0.0, 160.0, 18.0),
    );
    page.image(
        entry,
        "https://legacy.example/emote.png",
        "emote",
        Rect::new(160.0, 0.0, 18.0, 18.0),
    );
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        18,
        18,
        image::Rgba([210, 33, 88, 255]),
    ))
    .write_to(&mut bytes, image::ImageFormat::Png)
    .unwrap();
    {
        let mut state = engine.state.lock().unwrap();
        state.pages.insert("legacy".into(), page.snapshot());
        state.resources.insert(
            "https://legacy.example/emote.png".into(),
            bytes.into_inner(),
        );
    }
    let (entered, started) = mpsc::sync_channel(1);
    let (release, gate) = mpsc::sync_channel(1);
    let options = Options::default()
        .config(Config::default())
        .bookmarks(Bookmarks::default())
        .url("legacy.html")
        .view(View::Projection)
        .images(Images::Kitty);
    let mut d = app_with_presentation(
        Box::new(LegacyEngine {
            inner: engine,
            entered,
            release: Some(gate),
        }),
        options,
        rich_intuituive::ImagePresentation::new(
            rich_intuituive::Pixels::Kitty,
            rich_intuituive::KittyFeatures::default()
                .unicode_placeholders(true)
                .native_animation(true),
            rich_intuituive::PixelFormats::cells().with(rich_intuituive::Pixels::Kitty),
        ),
    )
    .driver(100, 30);
    started
        .recv_timeout(Duration::from_secs(2))
        .expect("legacy URI was not fetched");
    // The resource is still held: the text shows meanwhile, once its
    // reading has reached the screen (one settle can come before it).
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        d.settle();
        if d.screen().plain().join("\n").contains("Legacy useful text") {
            break;
        }
        assert!(
            Instant::now() < until,
            "text was held behind legacy resource"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    release.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        d.settle();
        let shown = d
            .screen()
            .lines()
            .into_iter()
            .flatten()
            .filter_map(|s| s.style.as_ref().and_then(rich_art::picture::PictureTag::of))
            .any(|tag| {
                rich_intuituive::Picture::find(tag.id, tag.version)
                    .is_some_and(|p| p.image().pixel(0, 0) == Some([210, 33, 88, 255]))
            });
        if shown {
            break;
        }
        assert!(
            Instant::now() < until,
            "legacy inline pixels never reached rendered body"
        );
        std::thread::yield_now();
    }
}
