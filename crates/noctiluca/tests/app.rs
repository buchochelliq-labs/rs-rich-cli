//! The browser app on intuiTUIve's driver, over a scripted engine that
//! serves Chrome's saved snapshots of the fixture pages: no browser and
//! no terminal. What the live tests check against Chrome, these check
//! for the app: views, hints, history, find, the F1 overlay, keys from
//! config, site keys and binding a key from the overlay.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use noctiluca::__private::engine::PageAction;
use noctiluca::__private::testing::{FakeEngine, FakeState};
use noctiluca::app::{Options, app};
use noctiluca::bookmarks::Bookmarks;
use noctiluca::config::{Config, View};
use rich_intuituive::Driver;

fn snapshots() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

/// The fake engine, its pages moved to `https://fixture.example/NAME.html`
/// so they have a host for site settings.
fn engine() -> FakeEngine {
    let engine = FakeEngine::from_dir(&snapshots()).unwrap();
    {
        let mut state = engine.state.lock().unwrap();
        for (name, snapshot) in state.pages.iter_mut() {
            let doc = &snapshot.dom["documents"][0];
            let at = doc["documentURL"].as_u64().unwrap() as usize;
            snapshot.dom["strings"][at] = format!("https://fixture.example/{name}.html").into();
        }
    }
    // A click on a link goes where it points (the fake engine's default).
    engine
}

fn options(config: Config, url: &str) -> Options {
    Options::default()
        .config(config)
        .bookmarks(Bookmarks::default())
        .url(url)
        .view(View::Reader)
        .images(noctiluca::config::Images::Ansi)
}

fn screen(driver: &Driver) -> String {
    driver.screen().plain().join("\n")
}

/// Settle the driver until the screen holds `text`.
fn wait_for(driver: &mut Driver, text: &str) {
    let start = Instant::now();
    loop {
        driver.settle();
        if screen(driver).contains(text) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{text:?} never showed:\n{}",
            screen(driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a page asks for in a dialog or a window is one line of the status
/// row: its text cut short, and never markup or a control character.
#[test]
fn a_pages_dialog_and_window_are_said_on_the_status_row() {
    use noctiluca::__private::engine::EngineEvent;
    let engine = engine();
    let fake = engine.state.clone();
    let options = options(Config::default(), "https://fixture.example/reader.html");
    let mut driver = app(Box::new(engine), options).driver(120, 30);
    wait_for(&mut driver, "Tiny drifters of the open sea");
    let asks = |text: String| EngineEvent::Dialog {
        kind: "confirm".into(),
        text,
        front: true,
    };
    let send = |event| fake.lock().unwrap().events.push(event);
    send(asks("[b]Leave[/b]\x1b[2J\u{202e} now?".into()));
    wait_for(
        &mut driver,
        "The page asks (dismissed): \u{201c}[b]Leave[/b][2J now?\u{201d}",
    );
    send(asks("on ".repeat(10_000)));
    wait_for(&mut driver, "(dismissed): \u{201c}on on on");
    send(EngineEvent::Window("https://ads.example/[link=x]".into()));
    wait_for(
        &mut driver,
        "The page tried to open a window: not opened · https://ads.example/[link=x]",
    );
    // The page is there as it was, and the next key clears the line.
    assert!(screen(&driver).contains("Tiny drifters of the open sea"));
    driver.press("r");
    driver.settle();
    assert!(!screen(&driver).contains("not opened"));
}

#[test]
fn a_page_reads_in_reader_mode_and_the_projection_is_one_key_away() {
    let mut driver = app(
        Box::new(engine()),
        options(Config::default(), "reader.html"),
    )
    .driver(80, 30);
    wait_for(&mut driver, "Tiny drifters of the open sea");
    let text = screen(&driver);
    assert!(text.contains("• Dinoflagellates"), "{text}");
    assert!(text.contains("reader"), "{text}");
    assert!(!text.contains("Hidden by"), "{text}");
    driver.press("r");
    wait_for(&mut driver, "projection");
    assert!(screen(&driver).contains("Plankton"));
}

#[test]
fn a_hint_follows_a_link_and_history_returns() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), options(Config::default(), "reader.html")).driver(80, 30);
    wait_for(&mut driver, "Tiny drifters");
    driver.press("f");
    wait_for(&mut driver, "[a]open sea");
    driver.press("a");
    wait_for(&mut driver, "The second page");
    assert!(
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::Click(_)))
    );
    driver.press("H");
    wait_for(&mut driver, "Tiny drifters");
    driver.press("L");
    wait_for(&mut driver, "You followed the link");
}

#[test]
fn find_highlights_and_moves_between_matches() {
    let mut driver = app(
        Box::new(engine()),
        options(Config::default(), "reader.html"),
    )
    .driver(80, 30);
    wait_for(&mut driver, "Tiny drifters");
    driver.press("/");
    driver.type_text("glow");
    driver.press("enter");
    wait_for(&mut driver, "match 1 of");
    driver.press("n");
    wait_for(&mut driver, "match 2 of");
}

#[test]
fn the_f1_overlay_lists_the_registry_with_reasons_and_follows_the_page() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), options(Config::default(), "reader.html")).driver(100, 40);
    wait_for(&mut driver, "Tiny drifters");
    driver.press("f1");
    wait_for(&mut driver, "Link hints");
    let text = screen(&driver);
    assert!(text.contains("Back (Nothing to go back to.)"), "{text}");
    assert!(text.contains("One tab is open"), "{text}");
    // The page moves while the overlay is open: it follows.
    state.lock().unwrap().go("second.html");
    wait_for(&mut driver, "Second page");
    let text = screen(&driver);
    assert!(
        text.lines()
            .any(|l| l.contains(" Back ") && l.trim_end().ends_with("H │")),
        "{text}"
    );
    assert!(!text.contains("Nothing to go back to"), "{text}");
    driver.press("esc");
}

#[test]
fn a_key_rebound_in_config_shows_in_f1_and_runs() {
    let config = Config::parse("[keys]\nhints = \"ctrl+g\"\n").unwrap();
    let mut driver = app(Box::new(engine()), options(config, "reader.html")).driver(100, 40);
    wait_for(&mut driver, "Tiny drifters");
    driver.press("f1");
    wait_for(&mut driver, "Link hints");
    assert!(
        screen(&driver)
            .lines()
            .any(|l| l.contains("Link hints") && l.contains("ctrl+g")),
        "{}",
        screen(&driver)
    );
    driver.press("esc");
    driver.press("ctrl+g");
    wait_for(&mut driver, "[a]open sea");
}

#[test]
fn a_site_key_overrides_a_global_one_only_on_its_site() {
    let config = Config::parse(
        r#"
        [site."https://fixture.example/reader.html"]
        keys = { f = { role = "link", name = "the second page" }, x = { role = "button", name = "Next page" } }
        "#,
    )
    .unwrap();
    assert!(config.warnings().is_empty(), "{:?}", config.warnings());
    let mut driver = app(Box::new(engine()), options(config, "reader.html")).driver(220, 40);
    wait_for(&mut driver, "Tiny drifters");
    // On its site, f is the site's: it follows "the second page".
    driver.press("f");
    wait_for(&mut driver, "You followed the link");
    // Elsewhere, f is link hints again.
    driver.press("f");
    wait_for(&mut driver, "[a]Back to the start");
    driver.press("esc");
    driver.press("H");
    wait_for(&mut driver, "Tiny drifters");
    // A site key whose element is not on the page is unavailable, and
    // says why, in F1 and when pressed.
    driver.press("f1");
    wait_for(&mut driver, "[site https://fixture.example/reader.html]");
    assert!(
        screen(&driver).contains("button \"Next page\" [site https://fixture.example/reader.html] (No button named \"Next page\" on this page.)"),
        "{}",
        screen(&driver)
    );
}

#[test]
fn binding_a_key_from_f1_writes_the_config_and_works_at_once() {
    let dir = std::env::temp_dir().join(format!("noctiluca-app-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, "# Mine.\n[startup]\nview = \"reader\"\n").unwrap();
    let config = Config::load(Some(&path)).unwrap();
    let engine = engine();
    let mut driver = app(Box::new(engine), options(config, "reader.html")).driver(100, 40);
    wait_for(&mut driver, "Tiny drifters");
    // Choose "Bind a key on this site…", then the link, then the key.
    driver.press("ctrl+k");
    wait_for(&mut driver, "to what?");
    // The first rows are the page's controls: the two links.
    driver.press("down enter");
    wait_for(&mut driver, "Press the key");
    driver.press("z");
    wait_for(&mut driver, "Enter binds it on fixture.example");
    driver.press("enter");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# Mine.\n"), "{text}");
    assert!(
        text.contains(
            "[site.\"fixture.example\".keys]\nz = { role = \"link\", name = \"the second page\" }"
        ),
        "{text}"
    );
    // It works at once.
    driver.press("z");
    wait_for(&mut driver, "You followed the link");
    // Binding a key that is taken says so, and asks.
    driver.press("H");
    wait_for(&mut driver, "Tiny drifters");
    driver.press("ctrl+k");
    wait_for(&mut driver, "to what?");
    driver.press("enter");
    wait_for(&mut driver, "Press the key");
    driver.press("z");
    wait_for(
        &mut driver,
        "already does link \"the second page\" here: Enter replaces it.",
    );
    driver.press("esc");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_form_field_commits_its_draft_and_a_password_stays_masked() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(Config::default(), "form.html")).driver(100, 40);
    wait_for(&mut driver, "Sign up");
    // Focus the name field by its hint, type, apply.
    driver.press("f");
    wait_for(&mut driver, "hints");
    driver.press("a");
    driver.press("end");
    driver.type_text(" Lovelace");
    wait_for(&mut driver, "edited");
    driver.press("enter");
    let start = Instant::now();
    loop {
        driver.settle();
        let actions = state.lock().unwrap().actions.clone();
        if actions
            .iter()
            .any(|a| matches!(a, PageAction::SetValue { value, .. } if value.ends_with("Lovelace")))
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no commit: {actions:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!screen(&driver).contains("hunter2"));
}

/// Open the box of search-results.html's query field from its hint.
fn open_search_field(driver: &mut Driver) {
    wait_for(driver, "Search [tide tables_]");
    driver.press("f");
    wait_for(driver, "hints");
    // The field's label: the one drawn right before its face.
    let text = screen(driver);
    let before = text.split("Search [tide tables_]").next().unwrap();
    let label = before
        .rsplit('[')
        .next()
        .and_then(|l| l.split(']').next())
        .unwrap()
        .to_string();
    for key in label.chars() {
        driver.press(&key.to_string());
    }
    wait_for(driver, "The \"Search\" field");
}

#[test]
fn a_search_box_with_suggestions_is_typed_in_and_enter_searches() {
    // The search fixture's query box is `<input role="combobox">`: a
    // text field, not a select. In the projection its hint opens a box
    // with the field; Enter applies what was typed, presses Enter in the
    // page's field (the page's search), and closes the box.
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(
        Box::new(engine),
        projection(Config::default(), "search-results-scrolled.html"),
    )
    .driver(100, 40);
    wait_for(&mut driver, "Search [tide tables_]");
    assert!(!screen(&driver).contains('▾'), "{}", screen(&driver));
    open_search_field(&mut driver);
    driver.press("end");
    driver.type_text(" today");
    // (Waited for, not read at once: the field draws on its next frame.)
    wait_for(&mut driver, "tide tables today");
    driver.press("enter");
    let start = Instant::now();
    loop {
        driver.settle();
        let actions = state.lock().unwrap().actions.clone();
        let set = actions.iter().position(
            |a| matches!(a, PageAction::SetValue { value, .. } if value == "tide tables today"),
        );
        let enter = actions
            .iter()
            .rposition(|a| matches!(a, PageAction::Key(key) if key.to_string() == "enter"));
        if let (Some(set), Some(enter)) = (set, enter) {
            assert!(enter > set, "{actions:?}");
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no search: {actions:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // The box is gone: the page is in view again. (It closes when the
    // tab's worker has answered: waited for, not read at once.)
    let start = Instant::now();
    while screen(&driver).contains("The \"Search\" field") {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            screen(&driver)
        );
        driver.settle();
        std::thread::yield_now();
    }
}

#[test]
fn a_fields_box_has_the_keyboard_from_the_key_that_opens_it() {
    // What is typed right after the key that opens a field's box goes
    // into the field: no frame need pass between the two, so nothing a
    // user types as the box appears is lost.
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "search-results-scrolled.html"),
    )
    .driver(100, 40);
    wait_for(&mut driver, "Search [tide tables_]");
    driver.press("f");
    wait_for(&mut driver, "hints");
    let text = screen(&driver);
    let before = text.split("Search [tide tables_]").next().unwrap();
    let label = before
        .rsplit('[')
        .next()
        .and_then(|l| l.split(']').next())
        .unwrap()
        .to_string();
    // The hint's last letter opens the box; the keys after it come
    // before the box is ever drawn.
    for key in label.chars() {
        driver.press(&key.to_string());
    }
    driver.press("end");
    driver.type_text(" today");
    wait_for(&mut driver, "The \"Search\" field");
    wait_for(&mut driver, "tide tables today");
}

#[test]
fn a_box_that_opens_has_the_keyboard_at_once() {
    // The address box, find and the history's search take what is typed
    // right after the key that opens them, with no frame between.
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "search-results-scrolled.html"),
    )
    .driver(100, 40);
    wait_for(&mut driver, "Search [tide tables_]");
    driver.press("o");
    driver.type_text("harbour");
    wait_for(&mut driver, "harbour");
    assert!(
        screen(&driver).contains("an address"),
        "{}",
        screen(&driver)
    );
    driver.press("esc");
    driver.settle();
    driver.press("/");
    driver.type_text("almanac");
    wait_for(&mut driver, "│almanac");
    assert!(
        screen(&driver).contains("Find in page"),
        "{}",
        screen(&driver)
    );
    driver.press("esc");
    driver.settle();
    driver.press("g h");
    driver.type_text("fixture");
    wait_for(&mut driver, "search: fixture");
    driver.press("esc");
    driver.settle();
    // The tabs list: the key after the one that opens it is the list's.
    driver.press("g l");
    driver.press("esc");
    driver.settle();
    assert!(
        !screen(&driver).contains("Enter goes to it"),
        "{}",
        screen(&driver)
    );
}

#[test]
fn a_popup_keeps_the_keys_that_leave_it() {
    // In a field's box every letter is the field's, but the chord bound
    // to the address bar still opens it, from inside the box.
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "search-results-scrolled.html"),
    )
    .driver(100, 40);
    open_search_field(&mut driver);
    driver.type_text("oq");
    assert!(screen(&driver).contains("The \"Search\" field"));
    driver.press("ctrl+l");
    wait_for(&mut driver, "Open: an address");
    assert!(!screen(&driver).contains("The \"Search\" field"));
}

#[test]
fn a_select_is_keyed_by_option_and_its_disabled_option_cannot_be_chosen() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(Config::default(), "form.html")).driver(100, 40);
    wait_for(&mut driver, "Mirror");
    // The hint of the Mirror select focuses it (the disabled button has
    // no hint: a, s, d, f, g, then h).
    driver.press("f");
    wait_for(&mut driver, "[h]");
    driver.press("h");
    driver.press("enter down enter");
    let start = Instant::now();
    loop {
        driver.settle();
        let actions = state.lock().unwrap().actions.clone();
        if let Some(PageAction::SelectOption { option, .. }) = actions
            .iter()
            .find(|a| matches!(a, PageAction::SelectOption { .. }))
        {
            // The third option, "Second mirror": the disabled second one,
            // which has the first one's value, was skipped by its key.
            assert_eq!(*option, 199);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no choice: {actions:?}\n{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The fake engine with the audio page's element ready to play.
fn audio_engine() -> FakeEngine {
    let engine = engine();
    engine.state.lock().unwrap().media.insert(
        3,
        noctiluca::__private::engine::Playback {
            paused: true,
            muted: false,
            volume: 1.0,
            time: 0.0,
            duration: Some(2.0),
            ended: false,
            ready: 4,
            failed: false,
            ..Default::default()
        },
    );
    engine
}

#[test]
fn media_controls_follow_the_element_and_run_from_keys_and_f1() {
    let engine = audio_engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), options(Config::default(), "audio.html")).driver(100, 30);
    wait_for(&mut driver, "audio: Test tone");
    wait_for(&mut driver, "Play");
    // Sound is off unless asked for, and the widget says so.
    assert!(
        screen(&driver).contains("sound is off: --audio turns it on"),
        "{}",
        screen(&driver)
    );
    driver.press("p");
    wait_for(&mut driver, "Pause");
    driver.press("alt+m");
    wait_for(&mut driver, "Unmute");
    driver.press("-");
    let start = Instant::now();
    while state.lock().unwrap().media[&3].volume > 0.95 {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no volume change"
        );
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    let playback = state.lock().unwrap().media[&3];
    assert!(!playback.paused && playback.muted && (playback.volume - 0.9).abs() < 1e-9);
    // F1 says what the media actions would do now.
    driver.press("f1");
    driver.type_text("media");
    wait_for(&mut driver, "Pause the media");
    assert!(
        screen(&driver).contains("Unmute the media"),
        "{}",
        screen(&driver)
    );
}

#[test]
fn the_media_keys_and_status_stay_on_the_video_that_has_a_source() {
    // #889: a source-less preview <video> sits before the main one. After
    // a pause the keys and the status line stay on the main video: the
    // status says its length, and a second `p` plays it again.
    use noctiluca::__private::engine::{MediaOp, Playback};
    use noctiluca::model::{MediaKind, Revisions, build};
    let page = build(
        &noctiluca::__private::testing::snapshot_file(&snapshots().join("two-videos.json"))
            .unwrap(),
        &mut Revisions::new(),
    );
    let videos: Vec<_> = page
        .media
        .iter()
        .filter(|m| m.kind == MediaKind::Video)
        .map(|m| m.node)
        .collect();
    let [preview, main] = videos[..] else {
        panic!("two videos: {videos:?}")
    };
    let engine = engine();
    let state = engine.state.clone();
    {
        let mut state = state.lock().unwrap();
        state.media.insert(
            preview,
            Playback {
                paused: true,
                muted: true,
                volume: 1.0,
                empty: true,
                ..Playback::default()
            },
        );
        state.media.insert(
            main,
            Playback {
                paused: false,
                muted: true,
                volume: 1.0,
                time: 1.0,
                duration: Some(5.0),
                ready: 4,
                ..Playback::default()
            },
        );
    }
    let mut driver = app(
        Box::new(engine),
        projection(Config::default(), "two-videos.html"),
    )
    .driver(120, 40);
    wait_for(&mut driver, "media PLAYING 0:01 / 0:05");
    let ops = || -> Vec<(i64, MediaOp)> {
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter_map(|a| match a {
                PageAction::Media { node, op } => Some((*node, *op)),
                _ => None,
            })
            .collect()
    };
    driver.press("p");
    wait_for(&mut driver, "media PAUSED 0:01 / 0:05");
    driver.press("p");
    wait_for(&mut driver, "media PLAYING");
    assert_eq!(ops(), [(main, MediaOp::Pause), (main, MediaOp::Play)]);
    assert!(!screen(&driver).contains("/ live"), "{}", screen(&driver));
}

#[test]
fn the_media_keys_stay_on_the_video_the_page_paused() {
    // #889: the preview <video> before the main one has a source but has
    // never played. The page's own button pauses the main one: the status
    // line goes on saying the main video, and `p` plays it again, not the
    // preview.
    use noctiluca::__private::engine::{MediaOp, Playback};
    use noctiluca::model::{MediaKind, Revisions, build};
    let page = build(
        &noctiluca::__private::testing::snapshot_file(&snapshots().join("two-videos.json"))
            .unwrap(),
        &mut Revisions::new(),
    );
    let videos: Vec<_> = page
        .media
        .iter()
        .filter(|m| m.kind == MediaKind::Video)
        .map(|m| m.node)
        .collect();
    let [preview, main] = videos[..] else {
        panic!("two videos: {videos:?}")
    };
    let engine = engine();
    let state = engine.state.clone();
    {
        let mut state = state.lock().unwrap();
        state.media.insert(
            preview,
            Playback {
                paused: true,
                muted: true,
                volume: 1.0,
                duration: Some(3.0),
                ready: 1,
                ..Playback::default()
            },
        );
        state.media.insert(
            main,
            Playback {
                paused: false,
                muted: true,
                volume: 1.0,
                time: 1.0,
                duration: Some(5.0),
                ready: 4,
                ..Playback::default()
            },
        );
    }
    let mut driver = app(
        Box::new(engine),
        projection(Config::default(), "two-videos.html"),
    )
    .driver(120, 40);
    wait_for(&mut driver, "media PLAYING 0:01 / 0:05");
    // The page pauses it, not a key of ours.
    state.lock().unwrap().media.get_mut(&main).unwrap().paused = true;
    wait_for(&mut driver, "media PAUSED 0:01 / 0:05");
    driver.press("p");
    wait_for(&mut driver, "media PLAYING 0:01 / 0:05");
    let ops: Vec<_> = state
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter_map(|a| match a {
            PageAction::Media { node, op } => Some((*node, *op)),
            _ => None,
        })
        .collect();
    assert_eq!(ops, [(main, MediaOp::Play)]);
}

#[test]
fn a_shops_ratings_read_natively_beside_a_cookie_banner() {
    // product-grid.html at 120x40: its cookie banner is a non-modal
    // role=dialog in a bar at the bottom. It covers nothing in place, so
    // the page keeps its adaptations: each card's stars read as the native
    // rating (no picture over it), and the rows under the pinned header
    // are not left blank.
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "product-grid.html").images(noctiluca::config::Images::Ansi),
    )
    .driver(120, 40);
    wait_for(&mut driver, "12,408");
    let rows = driver.screen().plain();
    let all = rows.join("\n");
    let rating = rows
        .iter()
        .find(|r| r.contains("12,408"))
        .unwrap_or_else(|| panic!("{all}"));
    assert!(rating.contains("★★★★½ 4.5 12,408"), "{all}");
    assert!(!rating.contains('▀'), "a picture over the rating: {all}");
    // The header's rows, then the page's first content at once.
    let header = rows.iter().position(|r| r.contains("Cart 3")).unwrap();
    assert!(rows[header + 1].contains("Brand"), "{all}");
}

#[test]
fn a_page_keeps_its_adaptations_under_a_consent_box_in_a_corner() {
    // corner-box.html at 100x40: a non-modal role=dialog fixed in the
    // bottom left corner, a third of the view wide. It floats over a
    // corner of the page, so the page keeps its adaptations: the two
    // paragraphs Chrome set 200 px apart are a couple of rows apart, not
    // ten (the whole page was drawn at Chrome's pixels while the box was
    // up, as under a modal dialog).
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "corner-box.html"),
    )
    .driver(100, 40);
    wait_for(&mut driver, "The second paragraph");
    let rows = driver.screen().plain();
    let all = rows.join("\n");
    let at = |words: &str| {
        rows.iter()
            .position(|r| r.contains(words))
            .unwrap_or_else(|| panic!("{words}: {all}"))
    };
    let apart = at("The second paragraph") - at("The first paragraph");
    assert!(apart <= 3, "{apart} rows apart: {all}");
    // The box is still drawn, with its buttons.
    assert!(all.contains("Accept"), "{all}");
}

#[test]
fn a_site_with_audio_off_keeps_its_media_muted() {
    let config = Config::parse("[site.\"fixture.example\"]\naudio = false\n").unwrap();
    let engine = audio_engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(config, "audio.html")).driver(100, 30);
    wait_for(&mut driver, "audio: Test tone");
    wait_for(&mut driver, "Unmute");
    assert!(state.lock().unwrap().media[&3].muted);
}

fn projection(config: Config, url: &str) -> Options {
    options(config, url).view(View::Projection)
}

#[test]
fn a_key_toggles_the_adapted_and_the_faithful_projection_and_about_lists_the_rules() {
    // adapt.html was laid out at 72 columns: a narrow terminal.
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "adapt.html"),
    )
    // Tall enough for every rule and the codec table under them.
    .driver(72, 48);
    wait_for(&mut driver, "≡ Sections: News Sea Sky About");
    driver.press("a");
    wait_for(&mut driver, "faithful");
    let text = screen(&driver);
    assert!(!text.contains("≡ Sections"), "{text}");
    driver.press("?");
    wait_for(&mut driver, "About Noctiluca");
    let text = screen(&driver);
    assert!(text.contains("off, the faithful projection"), "{text}");
    driver.press("esc");
    driver.press("a");
    wait_for(&mut driver, "≡ Sections");
    driver.press("?");
    wait_for(&mut driver, "active rules");
    let text = screen(&driver);
    // The growing rules list scrolls independently to the codec table.
    driver.press("end");
    let codecs = screen(&driver);
    assert!(codecs.contains("Codecs"), "{codecs}");
    assert!(codecs.contains("H.264 (MP4)"), "{codecs}");
    driver.press("home");
    for rule in ["decorative-images", "collapse-nav", "live-tail"] {
        let line = text.lines().find(|l| l.contains(rule)).unwrap();
        assert!(line.contains("on "), "{line}");
    }
    let line = text
        .lines()
        .find(|l| l.contains("text-over-pictures"))
        .unwrap();
    assert!(line.contains("off"), "{line}");
}

#[test]
fn the_config_switches_a_rule_off() {
    let config = Config::parse("[adapt]\ncollapse-nav = false\n").unwrap();
    assert!(config.warnings().is_empty(), "{:?}", config.warnings());
    let mut driver = app(Box::new(engine()), projection(config, "adapt.html")).driver(72, 40);
    wait_for(&mut driver, "Before the");
    assert!(!screen(&driver).contains('≡'));
    driver.press("?");
    wait_for(&mut driver, "About Noctiluca");
    let text = screen(&driver);
    let line = text
        .lines()
        .find(|l| l.contains("collapse-nav"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("off"), "{line}");
}

#[test]
fn a_live_log_scrolls_up_and_holds_then_follows_again() {
    let mut driver = app(
        Box::new(engine()),
        projection(Config::default(), "log-div.html"),
    )
    .driver(100, 30);
    wait_for(&mut driver, "ada: so blue");
    driver.press("{");
    wait_for(&mut driver, "paused");
    let text = screen(&driver);
    assert!(
        text.contains("ada: first light") && !text.contains("so blue"),
        "{text}"
    );
    driver.press("}");
    wait_for(&mut driver, "following its newest entries");
    assert!(screen(&driver).contains("ada: so blue"));
}

#[test]
fn a_page_opened_in_reader_mode_is_the_one_the_projection_shows() {
    let options = options(Config::default(), "second.html").view(View::Projection);
    let mut driver = app(Box::new(engine()), options).driver(80, 30);
    wait_for(&mut driver, "You followed the link");
    driver.press("r");
    wait_for(&mut driver, "reader");
    // Open another page from the address bar, in reader mode.
    driver.press("o");
    wait_for(&mut driver, "Open: an address");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "A lamp that glows");
    driver.press("r");
    wait_for(&mut driver, "projection");
    let text = screen(&driver);
    assert!(text.contains("A lamp that glows"), "{text}");
    assert!(!text.contains("You followed the link"), "{text}");
    // A hint, back and forward still show the right page in each view.
    driver.press("f");
    wait_for(&mut driver, "the guide");
    let label = screen(&driver)
        .split('[')
        .filter_map(|part| part.split_once("]the guide"))
        .map(|(label, _)| label.to_string())
        .next()
        .expect("a hint on the guide link");
    driver.type_text(&label);
    wait_for(&mut driver, "You followed the link");
    driver.press("H");
    wait_for(&mut driver, "A lamp that glows");
    driver.press("r");
    wait_for(&mut driver, "reader");
    assert!(screen(&driver).contains("A lamp that glows"));
    driver.press("L");
    wait_for(&mut driver, "You followed the link");
    driver.press("r");
    wait_for(&mut driver, "projection");
    let text = screen(&driver);
    assert!(text.contains("You followed the link"), "{text}");
    assert!(!text.contains("A lamp that glows"), "{text}");
}

/// `tests/fixtures/no-background.html` (`background` `None`) or
/// `with-background.html`, as Chrome lays them out at 800 CSS pixels.
fn plan(background: Option<&str>) -> noctiluca::__private::engine::PageSnapshot {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let name = if background.is_some() {
        "with-background"
    } else {
        "no-background"
    };
    let mut p = PageBuilder::new(
        &format!("https://fixture.example/{name}.html"),
        "Plan",
        800.0,
        200.0,
    );
    let body = p.body();
    if let Some(colour) = background {
        p.set_style(body, "background-color", colour);
    }
    let h1 = p.element(
        body,
        "H1",
        &[],
        &[("font-weight", "700")],
        Some(Rect::new(8.0, 21.0, 784.0, 37.0)),
    );
    p.text(h1, "Plan", Rect::new(8.0, 21.0, 70.0, 37.0));
    let para = p.element(body, "P", &[], &[], Some(Rect::new(8.0, 80.0, 784.0, 18.0)));
    p.text(
        para,
        "Ship the release on Friday.",
        Rect::new(8.0, 80.0, 210.0, 18.0),
    );
    p.snapshot()
}

/// The background colour of the cells of the row that shows `text`, in
/// the faithful projection (`--no-adapt`), with or without
/// `--transparent`.
fn page_backgrounds(transparent: bool, background: Option<&str>) -> Vec<Option<String>> {
    let dir = std::env::temp_dir().join(format!("noctiluca-bg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = FakeEngine::from_dir(&dir).unwrap();
    let name = if background.is_some() {
        "with-background"
    } else {
        "no-background"
    };
    engine
        .state
        .lock()
        .unwrap()
        .pages
        .insert(name.into(), plan(background));
    let config = Config::default()
        .with_transparent(transparent)
        .with_adapt(noctiluca::__private::adapt::Adapt::none());
    let url = format!("https://fixture.example/{name}.html");
    let mut driver = app(Box::new(engine), projection(config, &url)).driver(100, 20);
    wait_for(&mut driver, "Ship the release");
    let lines = driver.screen().lines();
    let row = driver
        .screen()
        .plain()
        .iter()
        .position(|l| l.contains("Ship the release"))
        .unwrap();
    lines[row]
        .iter()
        .map(|s| {
            s.style
                .as_ref()
                .and_then(|s| s.bgcolor())
                .map(|c| format!("{c:?}"))
        })
        .collect()
}

#[test]
fn transparent_lets_the_terminals_background_show_where_the_page_sets_none() {
    // Without it, the faithful projection is drawn on its backdrop.
    let backdrop = page_backgrounds(false, None);
    assert!(backdrop.iter().all(Option::is_some), "{backdrop:?}");
    // With it, a page with no background leaves the cells at the
    // terminal's default.
    let none = page_backgrounds(true, None);
    assert!(none.iter().all(Option::is_none), "{none:?}");
    // A page with its own background keeps it.
    let own = page_backgrounds(true, Some("rgb(255, 250, 230)"));
    assert!(own.iter().all(Option::is_some), "{own:?}");
}

#[test]
fn transparent_is_read_from_the_config() {
    let config = Config::parse("[startup]\ntransparent = true\n").unwrap();
    assert!(config.warnings().is_empty(), "{:?}", config.warnings());
    assert!(config.transparent());
    assert!(!Config::default().transparent());
}

/// A page `height` pixels long with a top bar and a cookie bar fixed to
/// the screen (a viewport 360 pixels tall: the driver's 24 rows less the
/// header and status bar's four, 18 pixels each), and a paragraph every
/// 100 pixels.
fn barred(height: f64) -> noctiluca::__private::engine::PageSnapshot {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new("https://fixture.example/barred.html", "Bars", 800.0, height);
    p.view(0.0, 360.0);
    let body = p.body();
    let mut y = 60.0;
    let mut n = 1;
    while y + 18.0 < height {
        let para = p.element(body, "P", &[], &[], Some(Rect::new(8.0, y, 784.0, 18.0)));
        p.text(
            para,
            &format!("Paragraph {n}"),
            Rect::new(8.0, y, 100.0, 18.0),
        );
        y += 100.0;
        n += 1;
    }
    let top = p.element(
        body,
        "DIV",
        &[],
        &[("position", "fixed"), ("background-color", "rgb(0, 0, 0)")],
        Some(Rect::new(0.0, 0.0, 800.0, 36.0)),
    );
    p.paint(top, 2);
    p.text(top, "Top bar", Rect::new(8.0, 9.0, 60.0, 18.0));
    let bottom = p.element(
        body,
        "DIV",
        &[],
        &[
            ("position", "fixed"),
            ("background-color", "rgb(255, 255, 255)"),
        ],
        Some(Rect::new(0.0, 324.0, 800.0, 36.0)),
    );
    p.paint(bottom, 3);
    p.text(bottom, "We use cookies", Rect::new(8.0, 333.0, 110.0, 18.0));
    p.snapshot()
}

fn barred_engine(height: f64) -> FakeEngine {
    let dir = std::env::temp_dir().join(format!("noctiluca-bars-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = FakeEngine::from_dir(&dir).unwrap();
    {
        let mut state = engine.state.lock().unwrap();
        state.pages.insert("barred".into(), barred(height));
        state.viewport_height = 360.0;
    }
    engine
}

#[test]
fn a_top_bar_stays_pinned_and_a_cookie_bar_docked_while_the_page_scrolls() {
    let engine = barred_engine(3000.0);
    let url = "https://fixture.example/barred.html";
    let mut driver = app(Box::new(engine), projection(Config::default(), url)).driver(80, 24);
    wait_for(&mut driver, "Paragraph 1");
    let rows = driver.screen().plain();
    // Under the address line, above the status bar.
    assert!(rows[2].contains("Top bar"), "{rows:#?}");
    assert!(rows[24 - 3].contains("We use cookies"), "{rows:#?}");
    assert_eq!(rows.iter().filter(|r| r.contains("Top bar")).count(), 1);
    // To the end of the page: both bars are where they were.
    driver.press("G");
    wait_for(&mut driver, "Paragraph 30");
    let rows = driver.screen().plain();
    assert!(
        !rows.iter().any(|r| r.trim_end().ends_with("Paragraph 1")),
        "{rows:#?}"
    );
    assert!(rows[2].contains("Top bar"), "{rows:#?}");
    assert!(rows[24 - 3].contains("We use cookies"), "{rows:#?}");
}

#[test]
fn a_page_that_fits_in_two_screens_is_not_scrolled_to_its_end() {
    let engine = barred_engine(600.0);
    let state = engine.state.clone();
    let url = "https://fixture.example/barred.html";
    let mut driver = app(Box::new(engine), projection(Config::default(), url)).driver(80, 24);
    wait_for(&mut driver, "Paragraph 5");
    driver.press("G");
    for _ in 0..20 {
        driver.advance(Duration::from_millis(40));
        std::thread::sleep(Duration::from_millis(5));
    }
    let actions = state.lock().unwrap().actions.clone();
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, PageAction::ScrollTo(y) if *y == f64::MAX)),
        "{actions:?}"
    );
}

#[test]
fn hints_in_the_reader_leave_no_old_cells_behind() {
    // The root is a layers stack; the reader's scroll view draws into a
    // buffer of its own, which must be cleared where a row no longer draws
    // (the hints move each control's face right).
    let mut driver =
        app(Box::new(engine()), options(Config::default(), "form.html")).driver(100, 40);
    wait_for(&mut driver, "Sign up");
    driver.press("f");
    wait_for(&mut driver, "[d]");
    let shown = screen(&driver);
    for stale in ["nSend", "newsews", "dAda", "Small Small"] {
        assert!(!shown.contains(stale), "{stale:?} in\n{shown}");
    }
}

/// How many times `text` shows on the screen.
fn count(driver: &Driver, text: &str) -> usize {
    screen(driver).matches(text).count()
}

/// Follow the first link through its hint: a command the engine runs.
fn click_first_link(driver: &mut Driver) {
    driver.press("f");
    wait_for(driver, "[a]open sea");
    driver.press("a");
    driver.settle();
}

#[test]
fn a_stopped_browser_says_why_once_and_reload_starts_another() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), options(Config::default(), "reader.html")).driver(100, 30);
    wait_for(&mut driver, "Tiny drifters");
    state.lock().unwrap().stopped = Some("Chrome: the browser closed: Killed".into());
    // The status line says why, and the key that restarts it.
    wait_for(
        &mut driver,
        "The browser stopped: Chrome exited (Killed). R restarts it",
    );
    // The first command after says so once; the next ones add nothing.
    click_first_link(&mut driver);
    wait_for(&mut driver, "Reload restarts it.");
    for _ in 0..2 {
        click_first_link(&mut driver);
        std::thread::sleep(Duration::from_millis(100));
        driver.settle();
    }
    assert_eq!(
        count(&driver, "The browser stopped"),
        1,
        "{}",
        screen(&driver)
    );
    assert!(!screen(&driver).contains("has gone"), "{}", screen(&driver));
    // Reload starts another browser, at the same page.
    driver.press("R");
    let start = Instant::now();
    while state.lock().unwrap().restarts == 0 && start.elapsed() < Duration::from_secs(10) {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state.lock().unwrap().restarts, 1);
    click_first_link(&mut driver);
    wait_for(&mut driver, "The second page");
}

#[test]
fn a_crashed_page_shows_a_notice_and_reload_brings_it_back() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), options(Config::default(), "reader.html")).driver(100, 30);
    wait_for(&mut driver, "Tiny drifters");
    {
        let mut state = state.lock().unwrap();
        state.crashed = true;
        // What the page shows once it is back.
        let second = state.pages["second"].clone();
        state.pages.insert("reader".into(), second);
    }
    wait_for(&mut driver, "The page crashed. R reloads it");
    // Nothing reads while it is crashed.
    std::thread::sleep(Duration::from_millis(200));
    driver.settle();
    assert!(
        screen(&driver).contains("Tiny drifters"),
        "{}",
        screen(&driver)
    );
    driver.press("R");
    wait_for(&mut driver, "The second page");
    assert!(!state.lock().unwrap().crashed);
    assert_eq!(state.lock().unwrap().restarts, 0, "the browser lived");
}

fn shop(config: Config, columns: u16, rows: u16) -> Driver {
    let mut driver = app(
        Box::new(engine()),
        projection(config, "product-grid.html").images(noctiluca::config::Images::Ansi),
    )
    .driver(columns, rows);
    wait_for(&mut driver, "12,408");
    driver
}

#[test]
fn a_shops_banner_label_and_shelf_arrows_take_no_rows_of_their_own() {
    let driver = shop(Config::default(), 120, 40);
    let rows = driver.screen().plain();
    let all = rows.join("\n");
    // The cookie banner, one row in Chrome, is one row: its actions
    // beside its text, on the last row of the page.
    let banner = rows
        .iter()
        .position(|r| r.contains("We use cookies to run the shop."))
        .unwrap_or_else(|| panic!("{all}"));
    assert!(rows[banner].contains("[ Accept ]"), "{all}");
    assert!(rows[banner].contains("[ Decline ]"), "{all}");
    assert!(rows[banner + 1].contains("projection ·"), "{all}");
    // The card's label goes in front of its title.
    assert!(all.contains("Sponsored · Tidewell 1.7 L"), "{all}");
    // The header's cart is on the header's row.
    let header = rows
        .iter()
        .position(|r| r.contains("Search the shop"))
        .unwrap();
    assert!(rows[header].contains("Cart 3"), "{all}");
}

#[test]
fn a_reflowed_grid_moves_the_shelf_under_it_and_the_strip_stands_for_its_arrows() {
    // At 100 columns the three cards snap to two a row: the third gains a
    // row of its own, and the shelf after the grid moves under it, its
    // strip with it.
    let driver = shop(Config::default(), 100, 60);
    let rows = driver.screen().plain();
    let all = rows.join("\n");
    let at = |text: &str| {
        rows.iter()
            .position(|r| r.contains(text))
            .unwrap_or_else(|| panic!("no {text}: {all}"))
    };
    assert!(at("$49.00") < at("Customers also viewed"), "{all}");
    assert!(at("Customers also viewed") < at("1–3 of 6"), "{all}");
    assert!(at("Kettle descaler") < at("1–3 of 6"), "{all}");
    assert!(
        !all.contains("Previous items") && !all.contains("Next items"),
        "{all}"
    );
}

#[test]
fn with_the_rules_off_the_banner_and_the_label_keep_their_rows() {
    let config = Config::parse("[adapt]\none-row-bars = false\nfold-labels = false\n").unwrap();
    let driver = shop(config, 120, 40);
    let rows = driver.screen().plain();
    let all = rows.join("\n");
    let banner = rows
        .iter()
        .position(|r| r.contains("We use cookies"))
        .unwrap_or_else(|| panic!("{all}"));
    assert!(!rows[banner].contains("Accept"), "{all}");
    assert!(!all.contains("Sponsored ·"), "{all}");
    // Its own row, beside the next card's title.
    assert!(
        rows.iter()
            .any(|r| r.trim_start().starts_with("Sponsored  ")),
        "{all}"
    );
}

#[test]
fn a_link_under_the_pointer_shows_as_a_link() {
    // A link that is its whole block (a headline) keeps its block's look,
    // with no underline; under the pointer it takes the link colour, and
    // its hint still reaches it.
    use rich_intuituive::interact::{Event, Mouse, MouseKind};
    let mut driver = app(
        Box::new(engine()),
        options(Config::default(), "front.html").view(View::Projection),
    )
    .driver(120, 40);
    wait_for(&mut driver, "Ferry timetable");
    let plain = driver.screen().plain();
    let row = plain
        .iter()
        .position(|l| l.contains("Ferry timetable"))
        .unwrap();
    let column = rich::cells::cell_len(&plain[row][..plain[row].find("Ferry timetable").unwrap()]);
    let underlined = |driver: &Driver| {
        let screen = driver.screen();
        let cell = screen.cell(column as u16, row as u16);
        screen
            .style(cell.style)
            .is_some_and(|s| s.underline() == Some(true))
    };
    assert!(!underlined(&driver), "a headline is not underlined");
    driver.event(Event::Mouse(Mouse::new(
        MouseKind::Moved,
        column as u16 + 2,
        row as u16,
    )));
    driver.settle();
    assert!(underlined(&driver), "under the pointer it is a link");
    // Off it, plain again.
    driver.event(Event::Mouse(Mouse::new(MouseKind::Moved, 60, row as u16)));
    driver.settle();
    assert!(!underlined(&driver));
    // And its hint is there.
    driver.press("f");
    wait_for(&mut driver, "hints");
    let hinted = driver.screen().plain();
    assert!(hinted.iter().any(|l| l.contains("]Ferry")), "{hinted:#?}");
}

#[test]
fn tabs_open_switch_close_and_reopen() {
    // One page is live: a tab is an address gone back to.
    let options = options(Config::default(), "second.html").view(View::Projection);
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options).driver(100, 30);
    wait_for(&mut driver, "You followed the link");
    assert!(!screen(&driver).contains("tab 1/"), "one tab says nothing");
    // A new tab, from its prompt.
    driver.press("O");
    wait_for(&mut driver, "Open in a new tab");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "A lamp that glows");
    wait_for(&mut driver, "tab 2/2");
    // The new tab is a page of its own in the browser: the first one
    // stays loaded behind it.
    {
        let state = state.lock().unwrap();
        assert_eq!(state.opened.len(), 2, "{:?}", state.opened);
        assert_eq!(state.background.len(), 1);
    }
    // The next tab, round the end, is the first: its page comes back, and
    // no address is opened again.
    driver.press("g t");
    wait_for(&mut driver, "You followed the link");
    wait_for(&mut driver, "tab 1/2");
    {
        let state = state.lock().unwrap();
        assert_eq!(state.opened.len(), 2, "{:?}", state.opened);
        assert_eq!(state.background.len(), 1);
    }
    // The list names both, the one in front marked.
    driver.press("g l");
    wait_for(&mut driver, "Enter goes to it");
    let list = screen(&driver);
    assert!(list.contains("https://fixture.example/docs.html"), "{list}");
    assert!(list.contains("● "), "{list}");
    driver.press("esc");
    // Closing the tab in front shows the other; one tab says nothing.
    driver.press("g x");
    wait_for(&mut driver, "A lamp that glows");
    driver.settle();
    assert!(!screen(&driver).contains("tab 1/"), "{}", screen(&driver));
    // Its page ended (the worker closes it in a moment); the other's was
    // never opened again.
    wait_engine(&state, "the closed tab's page ended", |s| {
        s.closed.len() == 1
    });
    {
        let state = state.lock().unwrap();
        assert_eq!(state.closed.len(), 1);
        assert!(state.background.is_empty());
        assert_eq!(state.opened.len(), 2, "{:?}", state.opened);
    }
    // The last tab stays.
    driver.press("g x");
    driver.settle();
    assert!(screen(&driver).contains("A lamp that glows"));
    // The closed tab comes back, in front.
    driver.press("g u");
    wait_for(&mut driver, "You followed the link");
    wait_for(&mut driver, "tab 2/2");
}

#[test]
fn the_history_is_searched_as_you_type_and_opens_a_page() {
    let options = options(Config::default(), "second.html").view(View::Projection);
    let mut driver = app(Box::new(engine()), options).driver(100, 30);
    wait_for(&mut driver, "You followed the link");
    driver.press("o");
    wait_for(&mut driver, "Open: an address");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "A lamp that glows");
    driver.press("g h");
    wait_for(&mut driver, "type to search");
    let all = screen(&driver);
    assert!(
        all.contains("second.html") && all.contains("docs.html"),
        "{all}"
    );
    // Words narrow it; a key that is an action elsewhere is typed here.
    driver.type_text("second");
    driver.settle();
    let found = screen(&driver);
    assert!(found.contains("search: second"), "{found}");
    assert!(
        !found
            .lines()
            .any(|l| l.contains('│') && l.contains("docs.html")),
        "{found}"
    );
    driver.press("enter");
    wait_for(&mut driver, "You followed the link");
}

#[test]
fn the_last_sessions_tabs_come_back_when_no_address_is_given() {
    use noctiluca::history::Tabs;
    let dir = std::env::temp_dir().join(format!("noctiluca-restore-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session.tsv");
    std::fs::write(
        &path,
        "active\t1\ntab\thttps://fixture.example/second.html\tSecond\n\
         tab\thttps://fixture.example/docs.html\tDocs\n",
    )
    .unwrap();
    let restore = Options::default()
        .config(Config::default())
        .bookmarks(Bookmarks::default())
        .tabs(Tabs::load(&path))
        .view(View::Projection);
    let mut driver = app(Box::new(engine()), restore).driver(100, 30);
    // The tab that was in front, and the other behind it.
    wait_for(&mut driver, "A lamp that glows");
    wait_for(&mut driver, "tab 2/2");
    driver.press("g T");
    wait_for(&mut driver, "You followed the link");
    drop(driver);
    // An address asked for opens in a tab of its own, in front.
    let asked = options(Config::default(), "https://fixture.example/reader.html")
        .tabs(Tabs::load(&path))
        .view(View::Projection);
    let mut driver = app(Box::new(engine()), asked).driver(100, 30);
    wait_for(&mut driver, "Plankton");
    wait_for(&mut driver, "/3");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_pages_kept_loaded_are_bounded_and_the_rest_say_so() {
    use noctiluca::__private::tab::MAX_LIVE_TABS;
    let options = options(Config::default(), "second.html").view(View::Projection);
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options).driver(100, 30);
    wait_for(&mut driver, "You followed the link");
    // One tab more than the browser keeps pages for.
    for n in 0..MAX_LIVE_TABS {
        driver.press("O");
        wait_for(&mut driver, "Open in a new tab");
        driver.type_text("https://fixture.example/docs.html");
        driver.press("enter");
        wait_for(&mut driver, &format!("tab {}/{}", n + 2, n + 2));
    }
    // The page longest in the background ended: the first tab's. (The
    // tab's worker is a thread of its own: it gets there in a moment.)
    let start = Instant::now();
    while state.lock().unwrap().closed.is_empty() && start.elapsed() < Duration::from_secs(10) {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    {
        let state = state.lock().unwrap();
        assert_eq!(state.closed.len(), 1, "{:?}", state.closed);
        assert_eq!(state.background.len(), MAX_LIVE_TABS - 1);
    }
    // The list says which tab has no page (once the app has heard which
    // pages are loaded: the worker says so after it closed the page).
    driver.press("g l");
    wait_for(&mut driver, "Enter goes to it");
    wait_for(&mut driver, "not loaded");
    let list = screen(&driver);
    assert_eq!(list.matches("not loaded").count(), 1, "{list}");
    let first = list.lines().find(|l| l.contains("second.html")).unwrap();
    assert!(first.contains("not loaded"), "{list}");
    // Shown again, it opens its address in a page of its own.
    let opened = state.lock().unwrap().opened.len();
    driver.press("enter");
    wait_for(&mut driver, "You followed the link");
    // (The tab's kept page shows at once; the worker opens the address
    // in a moment.)
    wait_engine(&state, "the address opened again", |s| {
        s.opened.len() == opened + 1
    });
}

#[test]
fn a_still_page_refused_its_first_reading_after_a_switch_is_read_again() {
    // The page that comes in front refuses a reading until its viewport
    // is applied. A page that sits still sends no ping to ask for another:
    // the tab asks again by itself, until a reading is given.
    let options = options(Config::default(), "second.html").view(View::Projection);
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options).driver(100, 30);
    wait_for(&mut driver, "You followed the link");
    driver.press("O");
    wait_for(&mut driver, "Open in a new tab");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "A lamp that glows");
    // The tab's worker is a thread of its own: what it has done is read
    // from the engine's own counts, waited for, never assumed from what
    // is on screen (the tab's kept page shows before any reading).
    let wait = |driver: &mut Driver, what: &str, done: &dyn Fn(&FakeState) -> bool| {
        let start = Instant::now();
        while !done(&state.lock().unwrap()) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{what} never happened"
            );
            driver.settle();
            std::thread::yield_now();
        }
    };
    // (Every reading of the new tab's page asked for so far is in.)
    wait(&mut driver, "the new tab's reading", &|s| s.reads >= 2);
    let (reads, opened) = {
        let mut state = state.lock().unwrap();
        state.refuse_after_switch = 2;
        (state.reads, state.opened.len())
    };
    driver.press("g t");
    // Both refusals are used up, and then a reading is given: the page
    // in front was read again, though it sent nothing to ask for it.
    wait(&mut driver, "the refused readings", &|s| {
        s.refusals == 0 && s.front == 0
    });
    wait(&mut driver, "the reading after them", &|s| s.reads > reads);
    wait_for(&mut driver, "You followed the link");
    assert_eq!(
        state.lock().unwrap().opened.len(),
        opened,
        "no address opened again"
    );
}

#[test]
fn a_tab_coming_back_shows_its_page_at_once_and_the_reading_follows() {
    // A reading from the browser takes time on a heavy page. The tab's
    // page as it was last read is shown at once on a switch, at the row
    // it was left on; the reading follows.
    let options = options(Config::default(), "second.html").view(View::Projection);
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options).driver(100, 30);
    wait_for(&mut driver, "You followed the link");
    driver.press("O");
    wait_for(&mut driver, "Open in a new tab");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "A lamp that glows");
    wait_for(&mut driver, "tab 2/2");
    // From here on a reading costs two seconds.
    state.lock().unwrap().read_cost = Duration::from_secs(2);
    let before = state.lock().unwrap().slow_reads;
    let pressed = Instant::now();
    driver.press("g t");
    wait_for(&mut driver, "You followed the link");
    let shown = pressed.elapsed();
    assert!(
        shown < Duration::from_millis(1000),
        "the tab's page took {shown:?} to show"
    );
    // No slow reading had ended when it showed: it was the kept page.
    assert_eq!(state.lock().unwrap().slow_reads, before);
    assert!(!screen(&driver).contains("A lamp that glows"));
}

/// Wait until the scripted engine's state holds `met`.
fn wait_engine(
    state: &std::sync::Arc<std::sync::Mutex<FakeState>>,
    what: &str,
    met: impl Fn(&FakeState) -> bool,
) {
    let start = Instant::now();
    while !met(&state.lock().unwrap()) {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Give the app `keys` without letting it look at what its tab sent
/// meanwhile ([`Driver::press`] settles before each key).
fn keys_unsettled(driver: &mut Driver, keys: &str) {
    for key in rich_interact::keymap::keys(keys) {
        driver.event(rich_intuituive::interact::Event::Key(key));
    }
}

#[test]
fn a_tab_with_no_page_read_yet_shows_nothing_of_the_tab_left() {
    // A new tab's page takes time to come. Until it does, the tab shows
    // an empty page, not the page of the tab left; and the page of the
    // tab left is not kept as the new tab's when it is left in turn
    // before its own page was read.
    let options = options(Config::default(), "second.html").view(View::Projection);
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options).driver(100, 30);
    wait_for(&mut driver, "You followed the link");
    // From here on the browser gives no reading.
    state.lock().unwrap().refusals = usize::MAX;
    driver.press("O");
    wait_for(&mut driver, "Open in a new tab");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "tab 2/2");
    wait_engine(&state, "the new page", |s| s.opened.len() == 2);
    driver.settle();
    let new = screen(&driver);
    assert!(!new.contains("You followed the link"), "{new}");
    // Back to the first tab: its page was kept.
    driver.press("g t");
    wait_for(&mut driver, "tab 1/2");
    wait_for(&mut driver, "You followed the link");
    // And to the second again, still not read: nothing of the first.
    driver.press("g t");
    wait_for(&mut driver, "tab 2/2");
    driver.settle();
    let again = screen(&driver);
    assert!(!again.contains("You followed the link"), "{again}");
    // Its own page, once the browser reads it.
    state.lock().unwrap().refusals = 0;
    wait_for(&mut driver, "A lamp that glows");
    assert!(!screen(&driver).contains("You followed the link"));
}

#[test]
fn a_reading_of_a_tab_passed_through_is_not_shown_for_the_tab_in_front() {
    // Two changes of tab, the second asked for before the app has looked
    // at the first one's answer: the browser read the tab passed through
    // on its way, and that reading is not the page of the tab in front.
    // With a reader's thread (as Chrome has) and without.
    for with_reader in [true, false] {
        let options = options(Config::default(), "second.html").view(View::Projection);
        let engine = engine();
        let state = engine.state.clone();
        state.lock().unwrap().with_reader = with_reader;
        let mut driver = app(Box::new(engine), options).driver(100, 30);
        wait_for(&mut driver, "You followed the link");
        driver.press("O");
        wait_for(&mut driver, "Open in a new tab");
        driver.type_text("https://fixture.example/docs.html");
        driver.press("enter");
        wait_for(&mut driver, "A lamp that glows");
        wait_for(&mut driver, "tab 2/2");
        driver.settle();
        // To the first tab. The browser takes the change and reads the
        // first tab's page; the app has not looked at its answers yet.
        let front = state.lock().unwrap().front;
        keys_unsettled(&mut driver, "g t");
        wait_engine(&state, "the first tab in front", |s| s.front != front);
        let reads = state.lock().unwrap().reads;
        wait_engine(&state, "the first tab read", |s| s.reads > reads);
        // From the next change on the browser gives no reading, so
        // nothing puts right what the app shows.
        state.lock().unwrap().refuse_after_switch = usize::MAX;
        // And to the second again, at once.
        keys_unsettled(&mut driver, "g t");
        wait_engine(&state, "the second tab in front", |s| s.front == front);
        wait_engine(&state, "a reading refused", |s| s.refusals < usize::MAX);
        // Every answer of the browser's is in.
        for _ in 0..20 {
            driver.settle();
            std::thread::sleep(Duration::from_millis(10));
        }
        let shown = screen(&driver);
        assert!(shown.contains("tab 2/2"), "{shown}");
        assert!(
            shown.contains("A lamp that glows"),
            "{with_reader}: {shown}"
        );
        assert!(
            !shown.contains("You followed the link"),
            "{with_reader}: {shown}"
        );
        assert!(
            shown.contains("fixture.example/docs.html"),
            "{with_reader}: {shown}"
        );
    }
}

#[test]
fn a_key_sequence_reads_as_one_key_in_the_key_row_and_the_actions() {
    // `g t` is two keys pressed one after the other: the key row and the
    // F1 list write it as one word, `gt`, so it does not read as two
    // hints (`g`, then `t next tab`) or as two keys that do the same
    // (`g/t`).
    let mut driver = app(
        Box::new(engine()),
        options(Config::default(), "reader.html"),
    )
    .driver(100, 30);
    wait_for(&mut driver, "Tiny drifters of the open sea");
    driver.press("O");
    wait_for(&mut driver, "Open in a new tab");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_for(&mut driver, "tab 2/2");
    let lines = driver.screen().plain();
    let keys = &lines[lines.len() - 1];
    assert!(keys.contains("gt next tab"), "{keys}");
    driver.press("f1");
    wait_for(&mut driver, "Link hints");
    driver.type_text("tab");
    wait_for(&mut driver, "Previous tab");
    let list = screen(&driver);
    let row = |label: &str| {
        list.lines()
            .find(|l| l.contains(label))
            .unwrap_or_else(|| panic!("{label:?} not in\n{list}"))
            .to_string()
    };
    assert!(row("Next tab").contains(" gt "), "{}", row("Next tab"));
    assert!(
        row("Previous tab").contains(" gT "),
        "{}",
        row("Previous tab")
    );
    assert!(
        row("Close this tab").contains(" gx "),
        "{}",
        row("Close this tab")
    );
}

/// The hint label drawn right before `face` on the screen.
fn hint_before(driver: &Driver, face: &str) -> String {
    let text = screen(driver);
    let before = text
        .split(face)
        .next()
        .unwrap_or_else(|| panic!("no {face:?} in\n{text}"));
    before
        .rsplit('[')
        .next()
        .and_then(|l| l.split(']').next())
        .unwrap()
        .to_string()
}

/// The first hint label on the screen.
fn first_label(driver: &Driver) -> String {
    let text = screen(driver);
    text.split('[')
        .skip(1)
        .filter_map(|l| l.split(']').next())
        .find(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_lowercase()))
        .unwrap_or_else(|| panic!("no hint label in\n{text}"))
        .to_string()
}

/// Settle the driver for a while: what a key set off has had its time.
fn settle_for(driver: &mut Driver, time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait until the engine has an action `which` accepts.
fn wait_action(
    state: &std::sync::Arc<std::sync::Mutex<FakeState>>,
    what: &str,
    driver: &mut Driver,
    which: impl Fn(&PageAction) -> bool,
) -> PageAction {
    let start = Instant::now();
    loop {
        driver.settle();
        if let Some(found) = state.lock().unwrap().actions.iter().find(|a| which(a)) {
            return found.clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no {what}: {:?}\n{}",
            state.lock().unwrap().actions,
            screen(driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_select_shows_the_option_the_arrows_reach_and_applies_it_only_on_enter() {
    // A page's select can do anything when its value changes (a sort
    // control reloads the page), so moving through its options sends
    // nothing: Down shows the next one, Esc puts the page's back, and
    // only Enter applies what is shown.
    let engine = engine().on_act(|action, state| {
        // The select sorts the page: choosing reloads it.
        if matches!(action, PageAction::SelectOption { .. }) {
            state.go("second.html");
        }
    });
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), projection(Config::default(), "form.html")).driver(100, 40);
    wait_for(&mut driver, "First mirror");
    driver.press("f");
    wait_for(&mut driver, "hints");
    let label = hint_before(&driver, "Mirror");
    for key in label.chars() {
        driver.press(&key.to_string());
    }
    wait_for(&mut driver, "The \"Mirror\" select");
    driver.press("down");
    wait_for(&mut driver, "Second mirror");
    settle_for(&mut driver, Duration::from_millis(300));
    let sent = |state: &std::sync::Arc<std::sync::Mutex<FakeState>>| {
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::SelectOption { .. }))
    };
    assert!(!sent(&state), "Down applied the option");
    assert!(
        screen(&driver).contains("Enter applies"),
        "{}",
        screen(&driver)
    );
    // Esc puts back the page's own value; the box stays.
    driver.press("esc");
    settle_for(&mut driver, Duration::from_millis(100));
    let text = screen(&driver);
    assert!(text.contains("First mirror"), "{text}");
    assert!(!text.contains("Second mirror"), "{text}");
    assert!(text.contains("The \"Mirror\" select"), "{text}");
    assert!(!sent(&state), "Esc applied the option");
    // Down, then Enter: the option shown is applied.
    driver.press("down");
    wait_for(&mut driver, "Second mirror");
    driver.press("enter");
    let chosen = wait_action(&state, "choice", &mut driver, |a| {
        matches!(a, PageAction::SelectOption { .. })
    });
    assert!(
        matches!(chosen, PageAction::SelectOption { option: 199, .. }),
        "{chosen:?}"
    );
    // The page reloaded under the box: the box for a select that is gone
    // closes, rather than showing an empty value.
    wait_for(&mut driver, "Second page");
    let start = Instant::now();
    while screen(&driver).contains("The \"Mirror\" select") {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            screen(&driver)
        );
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_hint_label_typed_as_the_page_changes_does_not_fall_through() {
    // Hints are up when the page is replaced (a reload, a script's
    // navigation): their labels were for the page that went. The label
    // being typed is swallowed, not run as the app's own keys (`a` turns
    // the adaptations off).
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(
        Box::new(engine),
        projection(Config::default(), "rank-table.html"),
    )
    .driver(100, 40);
    wait_for(&mut driver, "rank-table.html");
    wait_for(&mut driver, "row 1/");
    driver.press("f");
    wait_for(&mut driver, "hints");
    let label = first_label(&driver);
    assert!(label.len() >= 2, "a two-letter label: {label:?}");
    // The first letter, then the page changes, then the rest.
    let mut keys = label.chars();
    driver.press(&keys.next().unwrap().to_string());
    state.lock().unwrap().go("second.html");
    wait_for(&mut driver, "The second page");
    settle_for(&mut driver, Duration::from_millis(100));
    let before = screen(&driver);
    for key in keys {
        driver.press(&key.to_string());
    }
    settle_for(&mut driver, Duration::from_millis(100));
    // Nothing the rest of the label could mean ran: no view, no
    // adaptations, no scroll, no prompt, no control.
    assert_eq!(screen(&driver), before, "a key of the label fell through");
    assert!(
        !state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::Click(_))),
        "a control was used"
    );
    // The label is done: the next key is the app's again.
    driver.press("a");
    wait_for(&mut driver, "faithful");
}

#[test]
fn find_and_the_address_box_show_the_last_text_selected_so_typing_replaces_it() {
    let mut driver = app(
        Box::new(engine()),
        options(Config::default(), "reader.html"),
    )
    .driver(80, 30);
    wait_for(&mut driver, "Tiny drifters");
    driver.press("/");
    driver.type_text("glow");
    driver.press("enter");
    wait_for(&mut driver, "match 1 of");
    // Find again: the last query is there, selected; typing replaces it.
    driver.press("/");
    wait_for(&mut driver, "│glow");
    driver.type_text("sea");
    wait_for(&mut driver, "│sea");
    assert!(!screen(&driver).contains("glowsea"), "{}", screen(&driver));
    driver.press("esc");
    driver.settle();
    // Esc closes the box at once, its text selected.
    driver.press("/");
    wait_for(&mut driver, "│glow");
    driver.press("esc");
    settle_for(&mut driver, Duration::from_millis(50));
    assert!(
        !screen(&driver).contains("─ Find in page"),
        "{}",
        screen(&driver)
    );
    // Enter alone finds the last query again.
    driver.press("/");
    wait_for(&mut driver, "│glow");
    driver.press("enter");
    wait_for(&mut driver, "match 1 of");
    // The address box: the address, selected; typing replaces it.
    driver.press("ctrl+l");
    wait_for(&mut driver, "Open: an address");
    driver.type_text("second.html");
    wait_for(&mut driver, "│second.html");
    assert!(
        !screen(&driver).contains("reader.htmlsecond"),
        "{}",
        screen(&driver)
    );
}

#[test]
fn a_rich_text_editor_is_a_field_to_type_a_draft_in_that_never_posts() {
    // rich-editor.html: an answer form whose editor is a contenteditable
    // box with no role (ProseMirror), its own textarea hidden. Its hint
    // opens a field; Enter puts the draft in the editor, and nothing
    // posts the form.
    for page in ["rich-editor.html", "hidden-textarea.html"] {
        let engine = engine();
        let state = engine.state.clone();
        let mut driver = app(Box::new(engine), projection(Config::default(), page)).driver(100, 40);
        wait_for(&mut driver, "After the form");
        driver.press("f");
        wait_for(&mut driver, "hints");
        let label = hint_before(&driver, "[_]");
        for key in label.chars() {
            driver.press(&key.to_string());
        }
        wait_for(&mut driver, "This field");
        driver.type_text("Use --nocapture");
        wait_for(&mut driver, "Use --nocapture");
        driver.press("enter");
        let set = wait_action(
            &state,
            "draft",
            &mut driver,
            |a| matches!(a, PageAction::SetValue { value, .. } if value == "Use --nocapture"),
        );
        settle_for(&mut driver, Duration::from_millis(200));
        let actions = state.lock().unwrap().actions.clone();
        assert!(
            actions
                .iter()
                .all(|a| !matches!(a, PageAction::Click(_) | PageAction::Key(_))),
            "{page}: {set:?} then {actions:?}"
        );
    }
}

/// Open form.html's Mirror select in its box over the projection, from
/// its hint.
fn open_mirror_box(driver: &mut Driver) {
    wait_for(driver, "First mirror");
    driver.press("f");
    wait_for(driver, "hints");
    let label = hint_before(driver, "Mirror");
    for key in label.chars() {
        driver.press(&key.to_string());
    }
    wait_for(driver, "The \"Mirror\" select");
}

#[test]
fn an_option_shown_by_the_arrows_then_picked_in_the_list_is_applied() {
    // Down shows "Second mirror"; Space opens the list on it, and Enter
    // there picks it: it is applied, though the field showed it already.
    let engine = engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), projection(Config::default(), "form.html")).driver(100, 40);
    open_mirror_box(&mut driver);
    driver.press("down");
    wait_for(&mut driver, "Second mirror");
    driver.press("space");
    wait_for(&mut driver, "Unavailable mirror");
    driver.press("enter");
    let chosen = wait_action(&state, "choice", &mut driver, |a| {
        matches!(a, PageAction::SelectOption { .. })
    });
    assert!(
        matches!(chosen, PageAction::SelectOption { option: 199, .. }),
        "{chosen:?}"
    );
}

#[test]
fn a_selects_box_and_its_open_list_both_close_when_the_page_is_replaced() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver =
        app(Box::new(engine), projection(Config::default(), "form.html")).driver(100, 40);
    open_mirror_box(&mut driver);
    // Nothing shown to apply: Enter opens the list.
    driver.press("enter");
    wait_for(&mut driver, "Unavailable mirror");
    state.lock().unwrap().go("second.html");
    wait_for(&mut driver, "The second page");
    settle_for(&mut driver, Duration::from_millis(200));
    let text = screen(&driver);
    assert!(
        !text.contains("Unavailable mirror"),
        "the list stayed:\n{text}"
    );
    assert!(
        !text.contains("The \"Mirror\" select"),
        "the box stayed:\n{text}"
    );
}

#[test]
fn picture_descriptions_switch_on_and_off_with_a_key_and_persist() {
    // Off by default: the picture is drawn, so its alt text is not read
    // under it. `D` switches descriptions on (the `captions` adaptation),
    // says so, and saves the choice to the config file.
    let dir = std::env::temp_dir().join(format!("noctiluca-descriptions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, "# Mine.\n[startup]\nview = \"reader\"\n").unwrap();
    let config = Config::load(Some(&path)).unwrap();
    let mut driver = app(Box::new(engine()), options(config, "reader.html")).driver(100, 40);
    wait_for(&mut driver, "Tiny drifters");
    assert!(
        !screen(&driver).contains("A glowing wave"),
        "{}",
        screen(&driver)
    );
    driver.press("D");
    wait_for(&mut driver, "picture descriptions: on");
    wait_for(&mut driver, "image: A glowing wave");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# Mine.\n"), "{text}");
    assert!(text.contains("[adapt]\ncaptions = true"), "{text}");
    // A new start reads it back.
    assert!(
        Config::load(Some(&path))
            .unwrap()
            .adapt()
            .on(noctiluca::__private::adapt::Rule::Captions)
    );
    driver.press("D");
    wait_for(&mut driver, "picture descriptions: off");
    driver.settle();
    assert!(
        !screen(&driver).contains("A glowing wave"),
        "{}",
        screen(&driver)
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("captions = false"), "{text}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_fragment_the_page_sets_while_read_keeps_the_place() {
    // A docs site's scroll spy writes the heading in view into the
    // address (`history.replaceState(…, "#keywords")`) as the page is
    // read. That is the same document: the view stayed where it was read
    // to, but it went back to the top, its pictures lost.
    let engine = barred_engine(3000.0);
    let state = engine.state.clone();
    let url = "https://fixture.example/barred.html";
    let mut driver = app(Box::new(engine), projection(Config::default(), url)).driver(80, 24);
    wait_for(&mut driver, "Paragraph 1");
    driver.press("G");
    wait_for(&mut driver, "Paragraph 29");
    {
        let mut state = state.lock().unwrap();
        let snapshot = state.pages.get_mut("barred").unwrap();
        let doc = &snapshot.dom["documents"][0];
        let at = doc["documentURL"].as_u64().unwrap() as usize;
        snapshot.dom["strings"][at] = format!("{url}#paragraph-29").into();
        state
            .events
            .push(noctiluca::__private::engine::EngineEvent::Changed);
    }
    wait_for(&mut driver, "#paragraph-29");
    for _ in 0..10 {
        driver.advance(Duration::from_millis(40));
        std::thread::sleep(Duration::from_millis(5));
    }
    let rows = driver.screen().plain();
    assert!(rows.iter().any(|r| r.contains("Paragraph 29")), "{rows:#?}");
    assert!(
        !rows.iter().any(|r| r.trim_end().ends_with("Paragraph 1")),
        "{rows:#?}"
    );
}

#[test]
fn a_link_to_a_place_in_the_page_goes_there() {
    // A table of contents' link to a heading further down: Chrome scrolls
    // to it and the address takes its fragment, in the same document.
    use noctiluca::__private::engine::{EngineEvent, Rect};
    let url = "https://fixture.example/barred.html";
    let page = {
        let mut p = noctiluca::__private::testing::PageBuilder::new(url, "Bars", 800.0, 3000.0);
        p.view(0.0, 360.0);
        let body = p.body();
        let link = p.element(
            body,
            "A",
            &[("href", "#p25")],
            &[("display", "inline")],
            Some(Rect::new(8.0, 40.0, 160.0, 18.0)),
        );
        p.text(link, "To paragraph 25", Rect::new(8.0, 40.0, 160.0, 18.0));
        let mut y = 60.0;
        for n in 1..=29 {
            let para = p.element(body, "P", &[], &[], Some(Rect::new(8.0, y, 784.0, 18.0)));
            p.text(
                para,
                &format!("Paragraph {n}"),
                Rect::new(8.0, y, 100.0, 18.0),
            );
            y += 100.0;
        }
        p.snapshot()
    };
    let dir = std::env::temp_dir().join(format!("noctiluca-anchor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = FakeEngine::from_dir(&dir)
        .unwrap()
        .on_act(move |action, state| {
            if matches!(action, PageAction::Click(_)) {
                let snapshot = state.pages.get_mut("barred").unwrap();
                let at = snapshot.dom["documents"][0]["documentURL"]
                    .as_u64()
                    .unwrap() as usize;
                snapshot.dom["strings"][at] = format!("{url}#p25").into();
                // (A snapshot says where Chrome is scrolled.)
                snapshot.dom["documents"][0]["scrollOffsetY"] = (60.0 + 24.0 * 100.0).into();
                state.scroll_y = 60.0 + 24.0 * 100.0;
                state.events.push(EngineEvent::Changed);
            }
        });
    {
        let mut state = engine.state.lock().unwrap();
        state.pages.insert("barred".into(), page);
        state.viewport_height = 360.0;
    }
    let mut driver = app(Box::new(engine), projection(Config::default(), url)).driver(80, 24);
    wait_for(&mut driver, "To paragraph 25");
    driver.press("f");
    wait_for(&mut driver, "[a]");
    driver.press("a");
    wait_for(&mut driver, "#p25");
    wait_for(&mut driver, "Paragraph 25");
    let rows = driver.screen().plain();
    assert!(
        !rows.iter().any(|r| r.trim_end().ends_with("Paragraph 1")),
        "{rows:#?}"
    );
}

#[test]
fn a_link_to_the_top_of_the_page_goes_there() {
    // A "back to top" link, `href="#"`, at the foot of a long page: Chrome
    // scrolls to the top and the address takes the empty fragment, in the
    // same document. The view stayed at the foot.
    use noctiluca::__private::engine::{EngineEvent, Rect};
    let url = "https://fixture.example/barred.html";
    let page = {
        let mut p = noctiluca::__private::testing::PageBuilder::new(url, "Bars", 800.0, 3100.0);
        p.view(0.0, 360.0);
        let body = p.body();
        let mut y = 60.0;
        for n in 1..=29 {
            let para = p.element(body, "P", &[], &[], Some(Rect::new(8.0, y, 784.0, 18.0)));
            p.text(
                para,
                &format!("Paragraph {n}"),
                Rect::new(8.0, y, 100.0, 18.0),
            );
            y += 100.0;
        }
        let link = p.element(
            body,
            "A",
            &[("href", "#")],
            &[("display", "inline")],
            Some(Rect::new(8.0, y, 120.0, 18.0)),
        );
        p.text(link, "Back to top", Rect::new(8.0, y, 120.0, 18.0));
        p.snapshot()
    };
    let dir = std::env::temp_dir().join(format!("noctiluca-top-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = FakeEngine::from_dir(&dir)
        .unwrap()
        .on_act(move |action, state| {
            if matches!(action, PageAction::Click(_)) {
                let snapshot = state.pages.get_mut("barred").unwrap();
                let at = snapshot.dom["documents"][0]["documentURL"]
                    .as_u64()
                    .unwrap() as usize;
                snapshot.dom["strings"][at] = format!("{url}#").into();
                snapshot.dom["documents"][0]["scrollOffsetY"] = 0.0.into();
                state.scroll_y = 0.0;
                state.events.push(EngineEvent::Changed);
            }
        });
    {
        let mut state = engine.state.lock().unwrap();
        state.pages.insert("barred".into(), page);
        state.viewport_height = 360.0;
    }
    let mut driver = app(Box::new(engine), projection(Config::default(), url)).driver(80, 24);
    wait_for(&mut driver, "Paragraph 1");
    driver.press("G");
    wait_for(&mut driver, "Back to top");
    driver.press("f");
    wait_for(&mut driver, "[a]");
    driver.press("a");
    let start = Instant::now();
    let top = |rows: &[String]| {
        rows.iter()
            .any(|r| r.trim_start().starts_with("Paragraph 1 "))
    };
    while !top(&driver.screen().plain()) && start.elapsed() < Duration::from_secs(10) {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    let rows = driver.screen().plain();
    assert!(top(&rows), "{rows:#?}");
    std::fs::remove_dir_all(&dir).ok();
}
