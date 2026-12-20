//! Video in the app, over the scripted engine and Chrome's saved snapshot
//! of `video.html`: no browser. The header and the status bar as the PoC
//! drew them, the play mark, the media keys, frames from the screencast
//! drawn in the video's region, and the screencast stopping when the
//! video pauses or the pictures freeze.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use noctiluca::__private::engine::{MediaOp, PageAction, Playback};
use noctiluca::__private::testing::{FakeEngine, FakeState};
use noctiluca::app::{Options, app};
use noctiluca::bookmarks::Bookmarks;
use noctiluca::config::{Config, Images, View};
use noctiluca::model::{Revisions, build};
use rich_embed::{FrameMeta, RgbFrame as Pixels, ScreencastFrame};
use rich_intuituive::Driver;

const URL: &str = "https://fixture.example/video.html";
/// The video element's node in the snapshot.
const VIDEO: i64 = 20;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn engine() -> FakeEngine {
    let engine = FakeEngine::from_dir(&root().join("snapshots")).unwrap();
    {
        let mut state = engine.state.lock().unwrap();
        for (name, snapshot) in state.pages.iter_mut() {
            let doc = &snapshot.dom["documents"][0];
            let at = doc["documentURL"].as_u64().unwrap() as usize;
            snapshot.dom["strings"][at] = format!("https://fixture.example/{name}.html").into();
        }
        state.resource_root = Some(root().join("fixtures"));
        state.media.insert(
            VIDEO,
            Playback {
                paused: true,
                volume: 1.0,
                duration: Some(5.0),
                ready: 4,
                ..Playback::default()
            },
        );
    }
    engine
}

fn options(view: View) -> Options {
    Options::default()
        .config(Config::default())
        .bookmarks(Bookmarks::default())
        .url(URL)
        .view(view)
        .images(Images::Ansi)
}

fn screen(driver: &Driver) -> String {
    driver.screen().plain().join("\n")
}

/// The page's rows: the screen without the header (its `◀ ▶ ↻`) and the
/// status bar, where the play mark is looked for.
fn body(driver: &Driver) -> String {
    let rows = driver.screen().plain();
    rows[2..rows.len().saturating_sub(2)].join("\n")
}

fn wait(driver: &mut Driver, what: &str, ok: impl Fn(&Driver) -> bool) {
    let start = Instant::now();
    loop {
        driver.settle();
        if ok(driver) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what} never happened:\n{}",
            screen(driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for(driver: &mut Driver, text: &str) {
    wait(driver, &format!("{text:?}"), |d| screen(d).contains(text));
}

/// Wait until the page's video is read: its keys are in the key row.
fn wait_for_the_video(driver: &mut Driver) {
    wait(driver, "the video's keys", |d| {
        d.screen()
            .plain()
            .last()
            .is_some_and(|keys| keys.contains("play/pause"))
    });
}

fn state_is(
    driver: &mut Driver,
    state: &std::sync::Arc<std::sync::Mutex<FakeState>>,
    what: &str,
    ok: impl Fn(&FakeState) -> bool,
) {
    let start = Instant::now();
    while !ok(&state.lock().unwrap()) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what} never happened:\n{}",
            screen(driver)
        );
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A frame of the viewport, all of one colour, with the page unscrolled.
fn frame(rgb: [u8; 3]) -> ScreencastFrame {
    let (w, h) = (800, 720);
    ScreencastFrame::new(Pixels::new(w, h, rgb.repeat((w * h) as usize)).unwrap(), {
        let mut value = FrameMeta::default();
        value.page_scale = 1.0;
        value.device_width = w as f64;
        value.device_height = h as f64;
        value
    })
}

#[test]
fn the_header_and_status_bar_say_the_mode_the_address_and_the_media() {
    let mut driver = app(Box::new(engine()), options(View::Projection)).driver(100, 30);
    wait_for(&mut driver, "The bloom from the air");
    let lines = driver.screen().plain();
    // The header: the browser's mark and the title as a tab; then the
    // address row: the buttons, the address, and the view and the
    // pictures' protocol as a chip at the right edge.
    assert!(lines[0].starts_with(" ◐ ▌Video fixture "), "{}", lines[0]);
    assert!(
        lines[1].starts_with(&format!(" ◀ ▶ ↻  {URL} ")),
        "{}",
        lines[1]
    );
    assert!(lines[1].ends_with(" PROJECTION + CELLS  "), "{}", lines[1]);
    assert_eq!(rich::cells::cell_len(&lines[1]), 100, "{}", lines[1]);
    // The status bar: the row, then the keys; the media state once the
    // video plays.
    wait_for_the_video(&mut driver);
    let lines = driver.screen().plain();
    let status = &lines[lines.len() - 2];
    assert!(status.contains("row 1/"), "{status}");
    assert!(!status.contains("media"), "{status}");
    driver.press("p");
    wait_for(&mut driver, "media PLAYING");
    driver.press("p");
    wait_for(&mut driver, "media PAUSED 0:00 / 0:05");
    let lines = driver.screen().plain();
    let status = &lines[lines.len() - 2];
    // The app's config leaves sound off; over SSH the status says how
    // to turn it on.
    let off =
        if std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some() {
            "sound off over SSH (--audio)"
        } else {
            "sound off"
        };
    assert!(status.contains(off), "{status}");
    let keys = &lines[lines.len() - 1];
    assert!(keys.contains("p play/pause"), "{keys}");
    assert!(keys.contains("[/] seek"), "{keys}");
    // The play mark on the paused video.
    assert!(body(&driver).contains(" ▶ "), "{}", screen(&driver));
}

/// The status row, over the key row.
fn status(driver: &Driver) -> String {
    let lines = driver.screen().plain();
    lines[lines.len() - 2].clone()
}

#[test]
fn the_status_row_names_a_video_only_once_it_has_played() {
    // A video on the page nobody started is not news: the status row
    // says nothing of it (its keys are in the key row). Once it plays it
    // is named, and it stays named when the user pauses it.
    let mut driver = app(Box::new(engine()), options(View::Projection)).driver(100, 30);
    wait(&mut driver, "the video's keys", |d| {
        d.screen()
            .plain()
            .last()
            .is_some_and(|keys| keys.contains("p play/pause"))
    });
    driver.settle();
    assert!(!status(&driver).contains("media"), "{}", status(&driver));
    assert!(
        !status(&driver).contains("sound off"),
        "{}",
        status(&driver)
    );
    driver.press("p");
    wait(&mut driver, "the video named playing", |d| {
        status(d).contains("media PLAYING")
    });
    driver.press("p");
    wait(&mut driver, "the video named paused", |d| {
        status(d).contains("media PAUSED")
    });
}

#[test]
fn the_status_row_names_a_video_the_page_left_part_played() {
    // Paused past its start (by the page, before it was read), a video
    // has played: it is named.
    let engine = engine();
    engine
        .state
        .lock()
        .unwrap()
        .media
        .get_mut(&VIDEO)
        .unwrap()
        .time = 2.0;
    let mut driver = app(Box::new(engine), options(View::Projection)).driver(100, 30);
    wait(&mut driver, "the video named paused", |d| {
        status(d).contains("media PAUSED 0:02 / 0:05")
    });
}

#[test]
fn a_playing_video_shows_its_frames_and_the_keys_seek() {
    let engine = engine();
    let state = engine.state.clone();
    let page = build(&state.lock().unwrap().pages["video"], &mut Revisions::new());
    let rect = page.media.iter().find(|m| m.node == VIDEO).unwrap().rect;
    let mut driver = app(Box::new(engine), options(View::Projection)).driver(100, 40);
    wait_for_the_video(&mut driver);
    // Paused: no screencast.
    assert!(!state.lock().unwrap().screencast);
    driver.press("p");
    wait_for(&mut driver, "media PLAYING");
    // Playing on screen: the screencast runs, and its frames show in the
    // region in place of the play mark.
    state_is(&mut driver, &state, "the screencast", |s| s.screencast);
    // Drawn as character art, two pixels a cell: Chrome is asked for a
    // fraction of the page's pixels (an eighth of 8 x 18 pixel cells).
    state_is(&mut driver, &state, "a scaled screencast", |s| {
        s.screencast_scale == 0.125
    });
    state.lock().unwrap().frames.push(frame([255, 0, 0]));
    // The region's middle row, at its column: half blocks of the frame.
    let row = 2 + ((rect.y + rect.height / 2.0) / 18.0) as usize;
    let column = (rect.x / 8.0) as usize + 2;
    wait(&mut driver, "a red frame in the region", |d| {
        let screen = d.screen();
        let cell = screen.cell(column as u16, row as u16);
        let red = rich::Color::from_rgb(255, 0, 0);
        screen
            .style(cell.style)
            .is_some_and(|s| s.color() == Some(&red) && s.bgcolor() == Some(&red))
    });
    assert!(!body(&driver).contains(" ▶ "), "{}", screen(&driver));
    // `]` seeks five seconds on, `[` five back.
    driver.press("]");
    driver.press("[");
    state_is(&mut driver, &state, "two seeks", |s| {
        let seeks: Vec<_> = s
            .actions
            .iter()
            .filter_map(|a| match a {
                PageAction::Media {
                    op: MediaOp::Seek(d),
                    ..
                } => Some(*d),
                _ => None,
            })
            .collect();
        seeks == [5.0, -5.0]
    });
    // Frozen: the screencast stops, the video plays on.
    driver.press("f4");
    state_is(&mut driver, &state, "the screencast off", |s| !s.screencast);
    assert!(!state.lock().unwrap().media[&VIDEO].paused);
    driver.press("f4");
    state_is(&mut driver, &state, "the screencast again", |s| {
        s.screencast
    });
    // Paused: off again, and the play mark is back.
    driver.press("p");
    wait_for(&mut driver, "media PAUSED");
    state_is(&mut driver, &state, "the screencast off", |s| !s.screencast);
    wait(&mut driver, "the play mark", |d| body(d).contains(" ▶ "));
}

#[test]
fn a_click_on_the_video_plays_and_pauses_it() {
    let engine = engine();
    let state = engine.state.clone();
    let page = build(&state.lock().unwrap().pages["video"], &mut Revisions::new());
    let rect = page.media.iter().find(|m| m.node == VIDEO).unwrap().rect;
    let mut driver = app(Box::new(engine), options(View::Projection)).driver(100, 40);
    wait_for_the_video(&mut driver);
    let row = 2 + ((rect.y + rect.height / 2.0) / 18.0) as u16;
    let column = (rect.x / 8.0) as u16 + 2;
    driver.click(column, row);
    wait_for(&mut driver, "media PLAYING");
    driver.click(column, row);
    wait_for(&mut driver, "media PAUSED");
}

#[test]
fn theatre_mode_ends_when_its_tab_leaves_the_front() {
    // Theatre mode is of one page's video: another tab coming in front,
    // the mode ends and the whole viewport is cast again (not the box of
    // a video that is on another page).
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(View::Pixels)).driver(100, 30);
    wait_for_the_video(&mut driver);
    driver.press("F");
    wait(&mut driver, "theatre mode", |d| {
        screen(d).contains("theatre") && state.lock().unwrap().screencast_area.is_some()
    });
    driver.press("O");
    wait_for(&mut driver, "Open in a new tab");
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait(&mut driver, "the second tab, out of theatre mode", |d| {
        let shown = screen(d);
        shown.contains("pixels | tab 2/2")
            && !shown.contains("theatre |")
            && state.lock().unwrap().screencast_area.is_none()
    });
    // Back on the first tab, the page shows as a page, not as the video's
    // box.
    driver.press("g t");
    wait(&mut driver, "the first tab, as a page", |d| {
        let shown = screen(d);
        shown.contains("pixels | tab 1/2") && !shown.contains("theatre |")
    });
    assert!(state.lock().unwrap().screencast_area.is_none());
}
