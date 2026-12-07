//! Image stills on the tab's thread, over the scripted engine: a lazy
//! image with no picture yet gets no (blank) still, and gets one once its
//! picture loads, as when Chrome's scroll brings it near.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use noctiluca::__private::engine::EngineEvent;
use noctiluca::__private::tab::{Command, Tab, Update};
use noctiluca::__private::testing::FakeEngine;
use noctiluca::model::{Page, Revisions, build};

#[test]
fn a_lazy_image_gets_its_still_once_its_picture_has_loaded() {
    let engine =
        FakeEngine::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"))
            .unwrap();
    let state = engine.state.clone();
    let node = {
        let state = state.lock().unwrap();
        let page = build(&state.pages["reader"], &mut Revisions::new());
        page.media[0].node
    };
    state.lock().unwrap().not_loaded.insert(node);
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("reader.html".into()));
    let still = |page: &Page| {
        page.media
            .iter()
            .any(|m| m.node == node && m.still.is_some())
    };
    let mut last: Option<Arc<Page>> = None;
    let mut until = |deadline: Duration, done: &dyn Fn(&Page) -> bool| -> bool {
        let start = Instant::now();
        while start.elapsed() < deadline {
            if let Ok(Update::Page(page)) = updates.recv_timeout(Duration::from_millis(50)) {
                last = Some(page);
            }
            if last.as_deref().is_some_and(done) {
                return true;
            }
        }
        false
    };
    assert!(until(Duration::from_secs(10), &|p: &Page| !p
        .media
        .is_empty()));
    // Not loaded: no still, however long.
    assert!(!until(Duration::from_millis(500), &still));
    // It loads (its load event pings): the still comes.
    {
        let mut state = state.lock().unwrap();
        state.not_loaded.clear();
        state.events.push(EngineEvent::Changed);
    }
    assert!(until(Duration::from_secs(10), &still), "no still");
}

/// The tab's pages, as they come, until `done` holds or `deadline` passes.
fn wait_for(
    updates: &mpsc::Receiver<Update>,
    deadline: Duration,
    done: impl Fn(&Page) -> bool,
) -> Option<Arc<Page>> {
    let start = Instant::now();
    let mut last: Option<Arc<Page>> = None;
    while start.elapsed() < deadline {
        if let Ok(Update::Page(page)) = updates.recv_timeout(Duration::from_millis(50)) {
            last = Some(page);
        }
        if last.as_deref().is_some_and(&done) {
            return last;
        }
    }
    None
}

#[test]
fn pictures_are_decoded_from_the_files_the_page_loaded() {
    let engine =
        FakeEngine::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"))
            .unwrap();
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("news.html".into()));
    let images = |p: &Page| {
        p.media
            .iter()
            .filter(|m| m.kind == noctiluca::model::MediaKind::Image)
            .count()
    };
    let page = wait_for(&updates, Duration::from_secs(20), |p| {
        images(p) >= 5
            && p.media
                .iter()
                .filter(|m| m.kind == noctiluca::model::MediaKind::Image)
                .all(|m| m.picture.is_some())
    })
    .expect("every picture decoded");
    let by_src = |name: &str| {
        page.media
            .iter()
            .find(|m| m.src.ends_with(name))
            .unwrap_or_else(|| panic!("no {name}"))
    };
    // The original file, not Chrome's pixels of its box: its own size.
    let harbour = by_src("harbour.jpg").picture.clone().unwrap();
    assert_eq!(
        (harbour.image().width(), harbour.image().height()),
        (640, 360)
    );
    // The GIF keeps its frames, for Kitty to play or us to step.
    let tide = by_src("tide.gif").picture.clone().unwrap();
    assert!(tide.is_animated());
    assert_eq!(tide.frames().map(<[_]>::len), Some(12));
    // This figure caption ("The Saturday market reopened") does not
    // supply the original alt ("Fruit stalls under striped awnings").
    // Keep both meanings, just as for an uncaptioned picture.
    assert!(!by_src("market.jpg").captioned);
    assert!(!by_src("storm.jpg").captioned);
}

#[test]
fn a_picture_in_a_format_we_cannot_decode_is_taken_from_chromes_pixels() {
    // The Guardian serves AVIF to Chrome (it asks for it). rs-rich-art
    // does not read AVIF without its `avif` feature, and with it not this
    // file, which is a head only: the picture is Chrome's pixels of its
    // box, not a picture that never comes.
    let engine =
        FakeEngine::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"))
            .unwrap();
    let state = engine.state.clone();
    let harbour = {
        let state = state.lock().unwrap();
        let page = build(&state.pages["news"], &mut Revisions::new());

        page.media
            .iter()
            .find(|m| m.src.ends_with("harbour.jpg"))
            .expect("harbour.jpg")
            .clone()
    };
    // An AVIF file's head: recognised as AVIF, not readable.
    let mut avif = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf".to_vec();
    avif.resize(256, 0);
    assert_eq!(
        image::guess_format(&avif).ok(),
        Some(image::ImageFormat::Avif)
    );
    state
        .lock()
        .unwrap()
        .resources
        .insert(harbour.src.clone(), avif);
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("news.html".into()));
    let page = wait_for(&updates, Duration::from_secs(20), |p| {
        p.media
            .iter()
            .any(|m| m.src == harbour.src && m.picture.is_some())
    })
    .expect("the AVIF picture never came");
    let picture = page
        .media
        .iter()
        .find(|m| m.src == harbour.src)
        .and_then(|m| m.picture.clone())
        .unwrap();
    // Chrome's pixels of its box (the fake paints the box's size), not
    // the 640x360 file.
    assert_eq!(
        (picture.image().width(), picture.image().height()),
        (
            harbour.rect.width.max(1.0) as u32,
            harbour.rect.height.max(1.0) as u32
        )
    );
}

/// The news page's media, the tab's updates, and the page once the picture
/// at `src` (the one ending so) has come, with `bytes` served for it.
fn page_with_resource(name: &str, bytes: Vec<u8>) -> (noctiluca::model::Media, Arc<Page>) {
    let engine =
        FakeEngine::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"))
            .unwrap();
    let state = engine.state.clone();
    let media = {
        let state = state.lock().unwrap();
        let page = build(&state.pages["news"], &mut Revisions::new());

        page.media
            .iter()
            .find(|m| m.src.ends_with(name))
            .unwrap_or_else(|| panic!("no {name}"))
            .clone()
    };
    state
        .lock()
        .unwrap()
        .resources
        .insert(media.src.clone(), bytes);
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("news.html".into()));
    let page = wait_for(&updates, Duration::from_secs(20), |p| {
        p.media
            .iter()
            .any(|m| m.src == media.src && m.picture.is_some())
    })
    .unwrap_or_else(|| panic!("the picture for {name} never came"));
    (media, page)
}

#[test]
fn a_webp_picture_is_decoded_by_noctiluca_not_taken_from_chromes_pixels() {
    // harbour.jpg's pixels, served as a lossless WebP: decoded from the
    // file at its own 640x360, not Chrome's pixels of its box.
    let harbour =
        image::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/media/harbour.jpg"))
            .unwrap()
            .to_rgba8();
    let mut webp = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
        .encode(
            harbour.as_raw(),
            harbour.width(),
            harbour.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    assert_eq!(
        image::guess_format(&webp).ok(),
        Some(image::ImageFormat::WebP)
    );
    let (media, page) = page_with_resource("harbour.jpg", webp);
    let picture = page
        .media
        .iter()
        .find(|m| m.src == media.src)
        .and_then(|m| m.picture.clone())
        .unwrap();
    assert_eq!(
        (picture.image().width(), picture.image().height()),
        (640, 360)
    );
    assert_ne!(
        (picture.image().width(), picture.image().height()),
        (
            media.rect.width.max(1.0) as u32,
            media.rect.height.max(1.0) as u32
        )
    );
}

#[test]
fn an_animated_webp_keeps_its_frames() {
    // rs-rich-art's animated WebP fixture (ball.gif's 16 frames), served
    // in place of tide.gif: it moves, as the GIF does.
    let webp = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../rich-art/tests/fixtures/ball-animated.webp"),
    )
    .unwrap();
    let (media, page) = page_with_resource("tide.gif", webp);
    let picture = page
        .media
        .iter()
        .find(|m| m.src == media.src)
        .and_then(|m| m.picture.clone())
        .unwrap();
    assert!(picture.is_animated());
    assert_eq!(picture.frames().map(<[_]>::len), Some(16));
}

#[test]
fn an_inline_svg_drawing_gets_chromes_pixels() {
    // tests/fixtures/svg-logo.html as Chrome lays it out: two inline
    // <svg> drawings in the header (a logo and a wordmark), a link.
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    use noctiluca::model::MediaKind;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/svg-logo.html",
        "SVG logo fixture",
        800.0,
        100.0,
    );
    let body = p.body();
    let header = p.element(
        body,
        "HEADER",
        &[],
        &[("display", "flex")],
        Some(Rect::new(0.0, 0.0, 800.0, 48.0)),
    );
    for (x, width, label) in [(8.0, 96.0, "Glow"), (120.0, 80.0, "News")] {
        p.element(
            header,
            "svg",
            &[("role", "img"), ("aria-label", label)],
            &[("display", "inline")],
            Some(Rect::new(x, 10.0, width, 28.0)),
        );
    }
    let a = p.element(
        header,
        "A",
        &[("href", "#live")],
        &[("display", "inline")],
        Some(Rect::new(216.0, 15.0, 88.0, 18.0)),
    );
    p.text(a, "Watch Live", Rect::new(216.0, 15.0, 88.0, 18.0));
    let para = p.element(body, "P", &[], &[], Some(Rect::new(0.0, 64.0, 800.0, 18.0)));
    p.text(para, "The first story.", Rect::new(0.0, 64.0, 130.0, 18.0));
    let engine = FakeEngine::from_dir(&std::env::temp_dir().join("noctiluca-no-snapshots"))
        .unwrap_or_else(|_| {
            let dir = std::env::temp_dir().join(format!("noctiluca-svg-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            FakeEngine::from_dir(&dir).unwrap()
        });
    engine
        .state
        .lock()
        .unwrap()
        .pages
        .insert("svg-logo".into(), p.snapshot());
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("svg-logo.html".into()));
    let page = wait_for(&updates, Duration::from_secs(10), |p| {
        let drawings: Vec<_> = p
            .media
            .iter()
            .filter(|m| m.kind == MediaKind::Svg)
            .collect();
        drawings.len() == 2 && drawings.iter().all(|m| m.picture.is_some())
    });
    assert!(page.is_some(), "the drawings were never given pictures");
}

#[test]
fn every_picture_of_a_long_page_gets_its_still_with_no_more_pings() {
    // tests/fixtures/many-pictures.html as Chrome lays it out: thirty
    // stories down the page, each with a picture, all loaded. One batch
    // of stills follows each reading; the rest follow on their own.
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/many-pictures.html",
        "Many pictures fixture",
        800.0,
        6000.0,
    );
    let body = p.body();
    for k in 0..30 {
        let y = 200.0 * k as f64;
        let article = p.element(
            body,
            "ARTICLE",
            &[],
            &[],
            Some(Rect::new(0.0, y, 800.0, 200.0)),
        );
        let src = format!("file:///noctiluca/fixtures/media/field.jpg?{}", k + 1);
        p.image(
            article,
            &src,
            &format!("Field {}", k + 1),
            Rect::new(0.0, y, 160.0, 120.0),
        );
        let para = p.element(
            article,
            "P",
            &[],
            &[],
            Some(Rect::new(0.0, y + 136.0, 800.0, 18.0)),
        );
        p.text(
            para,
            &format!("Story {}", k + 1),
            Rect::new(0.0, y + 136.0, 70.0, 18.0),
        );
    }
    let dir = std::env::temp_dir().join(format!("noctiluca-many-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = FakeEngine::from_dir(&dir).unwrap();
    engine
        .state
        .lock()
        .unwrap()
        .pages
        .insert("many-pictures".into(), p.snapshot());
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("many-pictures.html".into()));
    let page = wait_for(&updates, Duration::from_secs(10), |p| {
        p.media.len() == 30 && p.media.iter().all(|m| m.still.is_some())
    });
    assert!(
        page.is_some(),
        "pictures past the first batches never got stills"
    );
}

#[test]
fn an_avif_picture_is_decoded_with_the_feature_and_taken_from_chrome_without() {
    // tests/fixtures/avif.html as Chrome lays it out.
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let src = "file:///noctiluca/fixtures/glow.avif";
    let mut p = PageBuilder::new(
        src.replace("glow.avif", "avif.html").as_str(),
        "AVIF fixture",
        800.0,
        120.0,
    );
    let body = p.body();
    let para = p.element(body, "P", &[], &[], Some(Rect::new(8.0, 16.0, 784.0, 18.0)));
    p.text(
        para,
        "A picture in AVIF:",
        Rect::new(8.0, 16.0, 140.0, 18.0),
    );
    p.image(body, src, "A glow", Rect::new(8.0, 50.0, 64.0, 64.0));
    let avif =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/glow.avif"))
            .unwrap();
    let dir = std::env::temp_dir().join(format!("noctiluca-avif-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = FakeEngine::from_dir(&dir).unwrap();
    {
        let mut state = engine.state.lock().unwrap();
        state.pages.insert("avif".into(), p.snapshot());
        state.resources.insert(src.into(), avif.clone());
    }
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(Box::new(engine), move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open("avif.html".into()));
    let page = wait_for(&updates, Duration::from_secs(10), |p| {
        p.media.first().is_some_and(|m| m.picture.is_some())
    })
    .expect("the picture was never drawn");
    let still = page.media[0].still.clone().unwrap();
    if cfg!(feature = "avif") {
        // The page's own bytes, decoded.
        assert_eq!(&still[..], &avif[..]);
    } else {
        // Chrome's pixels of the box, as PNG.
        assert!(still.starts_with(b"\x89PNG"));
    }
}
