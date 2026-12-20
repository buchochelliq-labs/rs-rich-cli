//! The pixel view (#818) on intuiTUIve's driver over the scripted engine:
//! the screencast's frames as row tiles in Kitty graphics, one changed
//! tile sent as one upload, a scroll by rows sending only the rows that
//! came into view, a click at its exact point, Noctiluca's own keys over
//! the pixels (hints, scrolling) with the keyboard given to a text field
//! that was picked, and the projection with a message where there are no
//! graphics.
//! Then the benchmark: bytes and frames a second, whole frames against
//! tiles, for a page scrolling and for one where only a caret blinks.

use std::path::Path;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage, Rgba, RgbaImage};
use noctiluca::__private::engine::PageAction;
use noctiluca::__private::testing::FakeEngine;
use noctiluca::app::{Options, app};
use noctiluca::bookmarks::Bookmarks;
use noctiluca::cdp::CELL;
use noctiluca::config::{Config, Images, View};
use rich_art::graphics::CellPixels;
use rich_art::picture::{Picture, Pixels};
use rich_art::tiles::{ScrollTiler, Tiler};
use rich_embed::{FrameMeta, ScreencastFrame};
use rich_intuituive::Driver;
use rich_intuituive::interact::Key;

const COLUMNS: u16 = 100;
const ROWS: u16 = 40;

fn engine() -> FakeEngine {
    FakeEngine::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")).unwrap()
}

fn options(images: Images) -> Options {
    Options::default()
        .config(Config::default())
        .bookmarks(Bookmarks::default())
        .url("reader.html")
        .view(View::Pixels)
        .images(images)
}

fn kitty_app(engine: FakeEngine) -> rich_intuituive::App {
    noctiluca::app::app_with_presentation(
        Box::new(engine),
        options(Images::Kitty),
        rich_intuituive::ImagePresentation::new(
            Pixels::Kitty,
            rich_intuituive::KittyFeatures::default()
                .unicode_placeholders(true)
                .native_animation(true),
            rich_intuituive::PixelFormats::cells().with(Pixels::Kitty),
        ),
    )
}

/// A screencast frame of `image`.
fn frame(image: &RgbImage) -> ScreencastFrame {
    ScreencastFrame::new(
        rich_embed::RgbFrame::new(image.width(), image.height(), image.as_raw().clone()).unwrap(),
        {
            let mut value = FrameMeta::default();
            value.scroll_x = 0.0;
            value.scroll_y = 0.0;
            value.offset_top = 0.0;
            value.page_scale = 1.0;
            value.device_width = image.width() as f64;
            value.device_height = image.height() as f64;
            value.timestamp = None;
            value
        },
    )
}

/// What the driver writes until `until` holds, over at most `rounds`.
fn written(driver: &mut Driver, rounds: usize, until: impl Fn(&str) -> bool) -> String {
    let mut out = String::new();
    for _ in 0..rounds {
        // Not `settle`, which draws and drops what it wrote.
        driver.update(clock());
        out.push_str(&driver.render().unwrap_or_default());
        if until(&out) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    out
}

/// The driver's clock: real time since the first call, so it never goes
/// back.
fn clock() -> Duration {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

fn screen(driver: &Driver) -> String {
    driver.screen().plain().join("\n")
}

#[test]
fn the_screencast_shows_as_tiles_and_one_change_sends_one_tile() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = kitty_app(engine).driver(COLUMNS, ROWS);
    driver.settle();
    // The tab starts the screencast for the view.
    let start = Instant::now();
    while !state.lock().unwrap().screencast {
        driver.settle();
        assert!(start.elapsed() < Duration::from_secs(5), "no screencast");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state.lock().unwrap().screencast_scale, 1.0);
    let mut page = RgbImage::from_pixel(800, 648, Rgb([250, 250, 250]));
    state.lock().unwrap().frames.push(frame(&page));
    // 100 x 36 cells in row tiles of 16 x 1: 7 x 36 tiles go up.
    let out = written(&mut driver, 300, |o| o.matches("a=T").count() >= 252);
    assert_eq!(out.matches("a=T").count(), 252);
    // A caret in one place: one tile goes up, and nothing else.
    std::thread::sleep(Duration::from_millis(400));
    for y in 40..50 {
        page.put_pixel(20, y, Rgb([0, 0, 0]));
    }
    state.lock().unwrap().frames.push(frame(&page));
    let mut out = written(&mut driver, 100, |o| o.contains("a=T"));
    out.push_str(&written(&mut driver, 10, |_| false));
    assert_eq!(out.matches("a=T").count(), 1);
    assert!(screen(&driver).contains("pixels"), "{}", screen(&driver));
}

#[test]
fn navigation_and_view_switch_discard_old_tiles_until_a_new_frame() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = kitty_app(engine).driver(80, 10);
    driver.settle();
    let start = Instant::now();
    while !state.lock().unwrap().screencast {
        driver.settle();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    let old = RgbImage::from_pixel(640, 108, Rgb([255, 0, 0]));
    state.lock().unwrap().frames.push(frame(&old));
    let output = written(&mut driver, 200, |o| o.contains("a=T"));
    assert!(output.contains("a=T"), "first frame was not uploaded");
    assert!(screen(&driver).contains(rich_art::kitty::PLACEHOLDER));
    driver.press("alt+x");
    driver.press("alt+x");
    assert!(
        !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "previous view's pixels returned without a frame"
    );
    state.lock().unwrap().frames.push(frame(&old));
    let output = written(&mut driver, 200, |o| o.contains("a=T"));
    assert!(output.contains("a=T"));
    state.lock().unwrap().go("docs.html");
    let start = Instant::now();
    while !screen(&driver).contains("docs.html") {
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "previous document's pixels survived navigation"
    );
}

/// Wait until `met` holds of the screen, settling the driver meanwhile.
fn wait_screen(driver: &mut Driver, what: &str, met: impl Fn(&str) -> bool) {
    let start = Instant::now();
    while !met(&screen(driver)) {
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{what}:\n{}",
            screen(driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_tab_switch_shows_the_new_tabs_pixels_and_never_the_old_tabs_tiles() {
    // Each tab is a page of its own: the tiles on screen are of the tab
    // in front. Another tab coming in front, they go at once, and none
    // come back (the tab's worker keeps the last frame it sent, to show
    // again when asked: not across a change of tab) until the browser
    // paints the new tab's page.
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = kitty_app(engine).driver(80, 10);
    driver.settle();
    let start = Instant::now();
    while !state.lock().unwrap().screencast {
        driver.settle();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    let first = RgbImage::from_pixel(640, 108, Rgb([255, 0, 0]));
    state.lock().unwrap().frames.push(frame(&first));
    let output = written(&mut driver, 200, |o| o.contains("a=T"));
    assert!(
        output.contains("a=T"),
        "the first tab's frame was not uploaded"
    );
    assert!(screen(&driver).contains(rich_art::kitty::PLACEHOLDER));
    // A second tab, at another page.
    driver.press("O");
    wait_screen(&mut driver, "the prompt", |s| {
        s.contains("Open in a new tab")
    });
    driver.type_text("https://fixture.example/docs.html");
    driver.press("enter");
    wait_screen(&mut driver, "the second tab", |s| s.contains("tab 2/2"));
    assert!(
        !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "the first tab's tiles under the second tab"
    );
    // Its page is read, and the view asks for its pixels again: the
    // worker has none of this page, and sends none of the other's.
    wait_screen(&mut driver, "the second tab's page", |s| {
        s.contains("docs.html")
    });
    let output = written(&mut driver, 30, |_| false);
    assert!(
        !output.contains("a=T") && !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "tiles with no frame of the second tab's page"
    );
    // The browser paints it: its own tiles.
    let second = RgbImage::from_pixel(640, 108, Rgb([0, 0, 255]));
    state.lock().unwrap().frames.push(frame(&second));
    let output = written(&mut driver, 200, |o| o.contains("a=T"));
    assert!(
        output.contains("a=T"),
        "the second tab's frame was not uploaded"
    );
    assert!(screen(&driver).contains(rich_art::kitty::PLACEHOLDER));
    // Back to the first: the second's tiles go, and the first's come
    // with its next frame, not from what was drawn of it before.
    driver.press("g t");
    wait_screen(&mut driver, "the first tab again", |s| {
        s.contains("tab 1/2")
    });
    assert!(
        !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "the second tab's tiles under the first tab"
    );
    let output = written(&mut driver, 30, |_| false);
    assert!(
        !output.contains("a=T") && !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "tiles with no new frame of the first tab's page"
    );
    state.lock().unwrap().frames.push(frame(&first));
    let output = written(&mut driver, 200, |o| o.contains("a=T"));
    assert!(
        output.contains("a=T"),
        "the first tab's frame was not uploaded again"
    );
    // One page was opened for each tab, and none again.
    assert_eq!(state.lock().unwrap().opened.len(), 2);
}

#[test]
fn navigation_discards_old_tiles_until_a_new_frame() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = kitty_app(engine).driver(80, 10);
    driver.settle();
    let start = Instant::now();
    while !state.lock().unwrap().screencast {
        driver.settle();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    let old = RgbImage::from_pixel(640, 108, Rgb([255, 0, 0]));
    state.lock().unwrap().frames.push(frame(&old));
    let output = written(&mut driver, 200, |o| o.contains("a=T"));
    assert!(output.contains("a=T"), "first frame was not uploaded");
    assert!(screen(&driver).contains(rich_art::kitty::PLACEHOLDER));
    state.lock().unwrap().go("docs.html");
    let start = Instant::now();
    while !screen(&driver).contains("docs.html") {
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !screen(&driver).contains(rich_art::kitty::PLACEHOLDER),
        "previous document's pixels survived navigation"
    );
}

#[test]
fn a_click_lands_at_its_point_and_noctilucas_keys_stay_its_own() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = kitty_app(engine).driver(COLUMNS, ROWS);
    driver.settle();
    state
        .lock()
        .unwrap()
        .frames
        .push(frame(&RgbImage::from_pixel(800, 648, Rgb([9, 9, 9]))));
    written(&mut driver, 100, |o| o.contains("a=T"));
    // The view starts under the two rows of the address bar. The click is
    // on no text field, so the keyboard stays Noctiluca's: `j` scrolls the
    // page by rows, and only Enter (the page's own focus) goes to it.
    driver.click(10, 5);
    driver.press("j");
    driver.press("enter");
    let start = Instant::now();
    loop {
        driver.settle();
        let actions = state.lock().unwrap().actions.clone();
        let point = actions.iter().find_map(|a| match a {
            PageAction::ClickPoint { x, y } => Some((*x, *y)),
            _ => None,
        });
        let keys: Vec<Key> = actions
            .iter()
            .filter_map(|a| match a {
                PageAction::Key(k) => Some(*k),
                _ => None,
            })
            .collect();
        let scrolls: Vec<f64> = actions
            .iter()
            .filter_map(|a| match a {
                PageAction::ScrollTo(y) => Some(*y),
                _ => None,
            })
            .collect();
        if let Some((x, y)) = point
            && keys.len() == 1
            && !scrolls.is_empty()
        {
            // The middle of cell 10 of row 3 of the view.
            assert_eq!(x, 10.5 * CELL.0 as f64);
            assert_eq!(y, 3.5 * CELL.1 as f64);
            assert_eq!(keys, [Key::parse("enter").unwrap()]);
            // Three rows down, on a whole row.
            assert_eq!(scrolls, [3.0 * CELL.1 as f64]);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{actions:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Alt+X leaves the view for the projection, and the screencast stops.
    driver.press("alt+x");
    let start = Instant::now();
    while state.lock().unwrap().screencast || !screen(&driver).contains("projection view") {
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn without_graphics_the_view_is_block_characters_with_the_pages_text() {
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(Images::Ansi)).driver(COLUMNS, ROWS);
    // The screencast runs for the view, at half the page's size: four
    // pixels a cell across.
    let start = Instant::now();
    while !state.lock().unwrap().screencast {
        driver.settle();
        assert!(start.elapsed() < Duration::from_secs(5), "no screencast");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state.lock().unwrap().screencast_scale, 0.5);
    // A frame: the left half dark, the right half light, with the ink
    // of small type across it (a pixel in three, every third row): text
    // is written only where the frame shows the browser painted some.
    let page = RgbImage::from_fn(200, 162, |x, y| {
        let ink = x % 3 == 0 && y % 3 == 0;
        match (x < 100, ink) {
            (true, false) => Rgb([10, 20, 60]),
            (true, true) => Rgb([230, 230, 240]),
            (false, false) => Rgb([250, 250, 250]),
            (false, true) => Rgb([20, 20, 20]),
        }
    });
    let mut cast = frame(&page);
    cast.meta.device_width = 800.0;
    cast.meta.device_height = 648.0;
    state.lock().unwrap().frames.push(cast);
    // The page's text is written as text, over the frame's colours.
    let start = Instant::now();
    while !screen(&driver).contains("Tiny drifters") {
        driver.update(clock());
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let shown = screen(&driver);
    assert!(shown.contains("PIXELS + CELLS"), "{shown}");
    assert!(shown.contains("Plankton"), "{shown}");
    // No picture goes to the terminal: cells only.
    let out = written(&mut driver, 5, |_| false);
    assert!(!out.contains("\x1b_G") && !out.contains("\x1bP"), "{out:?}");
    // Alt+X is the projection, and the screencast stops.
    driver.press("alt+x");
    let start = Instant::now();
    while state.lock().unwrap().screencast || !screen(&driver).contains("projection view") {
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The darkest colour a cell shows: its character's, if it has one, or
/// its background's.
fn darkest(driver: &Driver, col: u16, row: u16) -> u32 {
    let screen = driver.screen();
    let cell = screen.cell(col, row);
    let style = screen.style(cell.style).cloned().unwrap_or_default();
    let glyph = screen.plain()[row as usize].chars().nth(col as usize);
    let luma = |c: Option<&rich::Color>| {
        c.map_or(u32::MAX, |c| {
            let Some(t) = c.get_truecolor() else {
                return u32::MAX;
            };
            (299 * u32::from(t.red) + 587 * u32::from(t.green) + 114 * u32::from(t.blue)) / 1000
        })
    };
    let ground = luma(style.bgcolor());
    if glyph.is_some_and(|g| g != ' ') {
        ground.min(luma(style.color()))
    } else {
        ground
    }
}

#[test]
fn in_block_cells_small_marks_keep_their_ink() {
    // A list's bullets and a link's underline are a few pixels of ink
    // the text layer does not write: Chrome paints them, and the cells
    // must show them, not a tint of the ground.
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(Images::Ansi)).driver(COLUMNS, ROWS);
    let start = Instant::now();
    while !state.lock().unwrap().screencast {
        driver.settle();
        assert!(start.elapsed() < Duration::from_secs(5), "no screencast");
        std::thread::sleep(Duration::from_millis(10));
    }
    let scale = state.lock().unwrap().screencast_scale;
    // The page as Chrome paints it, 800 x 648 CSS pixels: white, with a
    // bullet (a dot five pixels across) and an underline one pixel high,
    // right of the page's text.
    let ink = |x: u32, y: u32| {
        let dot = (601..606).contains(&x) && (101..106).contains(&y);
        let rule = (560..640).contains(&x) && y == 300;
        dot || rule
    };
    // Scaled as Chrome scales the screencast: each pixel the mean of the
    // page's pixels under it.
    let (w, h) = ((800.0 * scale) as u32, (648.0 * scale) as u32);
    let step = (1.0 / scale) as u32;
    let page = RgbImage::from_fn(w, h, |x, y| {
        let mut sum = 0u32;
        for dy in 0..step {
            for dx in 0..step {
                sum += if ink(x * step + dx, y * step + dy) {
                    0
                } else {
                    250
                };
            }
        }
        let v = (sum / (step * step)) as u8;
        Rgb([v, v, v])
    });
    let mut cast = frame(&page);
    cast.meta.device_width = 800.0;
    cast.meta.device_height = 648.0;
    state.lock().unwrap().frames.push(cast);
    // The frame is drawn: its white ground is in the cells.
    let start = Instant::now();
    while darkest(&driver, 50, 30) != 250 {
        driver.update(clock());
        driver.settle();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            screen(&driver)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // Cells are 8 x 18 CSS pixels, under the two rows of the header.
    let at = |x: u32, y: u32| ((x / 8) as u16, (2 + y / 18) as u16);
    // The bullet is dark ink in its cell.
    let (col, row) = at(603, 103);
    let dot = darkest(&driver, col, row);
    assert!(dot <= 96, "the bullet's cell is {dot} at its darkest");
    // The underline is a line of ink along its cells.
    let (_, row) = at(600, 300);
    for col in at(568, 0).0..at(632, 0).0 {
        let line = darkest(&driver, col, row);
        assert!(
            line <= 160,
            "the underline's cell {col} is {line} at its darkest"
        );
    }
}

#[test]
fn in_block_cells_a_lists_markers_are_written_before_its_items() {
    // A list's bullets and numbers are text Chrome paints (`::marker`):
    // in block cells they are written as text, as the items' words are,
    // where Chrome has them, before each item.
    use noctiluca::__private::pixel_view::text_layer;
    use noctiluca::model::{Revisions, build};
    use rich_art::cells::ColorCell;
    let page = build(
        &noctiluca::__private::testing::snapshot_file(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/reader.json"),
        )
        .unwrap(),
        &mut Revisions::new(),
    );
    let (cols, rows) = (100, 40);
    let inked = ColorCell {
        glyph: '▘',
        fg: [20, 20, 20],
        bg: [255, 255, 255],
    };
    let runs = text_layer(&page, &vec![vec![inked; cols]; rows], 0.0, cols, rows);
    let mut lines = vec![vec![' '; cols]; rows];
    for run in &runs {
        for (at, c) in run.text.chars().enumerate() {
            if let Some(cell) = lines[run.row].get_mut(run.column + at) {
                *cell = c;
            }
        }
    }
    let lines: Vec<String> = lines
        .into_iter()
        .map(|l| l.into_iter().collect::<String>().trim_end().to_string())
        .collect();
    let line = |text: &str| {
        lines
            .iter()
            .find(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text:?} not in {lines:#?}"))
            .trim_start()
            .to_string()
    };
    assert_eq!(line("Dinoflagellates"), "• Dinoflagellates");
    assert_eq!(line("Noctiluca"), "◦ Noctiluca");
    assert_eq!(line("Copepods"), "• Copepods");
    assert_eq!(line("Bloom"), "1. Bloom");
    assert_eq!(line("Glow"), "2. Glow");
}

/// A long page of text-like rows: dark marks on light, varied by row.
fn long_page(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let line = y / 18;
        let ink = (y % 18) < 12 && (x / 7 + line * 3) % 11 < 7 && x % 7 < 5 && line % 6 != 5;
        if ink {
            Rgba([20, 20, 30 + (line % 40) as u8, 255])
        } else {
            Rgba([250, 250, 248, 255])
        }
    })
}

/// Bytes a frame costs whole, through Kitty, in `cols` x `rows` cells.
fn whole(frame: &RgbaImage, cols: usize, rows: usize) -> usize {
    Picture::from_rgba(frame.width(), frame.height(), frame.as_raw().clone())
        .unwrap()
        .encode(Pixels::Kitty, cols, rows)
        .unwrap()
        .len()
}

#[test]
fn benchmark_whole_frames_against_tiles() {
    let (cols, rows) = (100usize, 36usize);
    let (width, height) = (800u32, 648u32);
    let page = long_page(width, height * 8);
    let budget = 4.0 * 1024.0 * 1024.0;
    let fps = |bytes_per_frame: f64| (budget / bytes_per_frame.max(1.0)).min(30.0);
    let mut report = Vec::new();
    // Scrolling: 54 pixels (three rows) a frame, for 30 frames.
    let mut tiler = Tiler::default();
    let (mut full, mut tiled) = (0usize, 0usize);
    for k in 0..30u32 {
        let view = image::imageops::crop_imm(&page, 0, k * 54, width, height).to_image();
        let changed = tiler.update(&rich_art::Raster::from((view).clone()), cols, rows);
        // The first frame is the same for both: it is not counted. (Two
        // encodings of one frame need not be the same length, so it is
        // skipped rather than added and taken away.)
        if k > 0 {
            full += whole(&view, cols, rows);
            tiled += tiler
                .encode(&changed, Pixels::Kitty)
                .iter()
                .map(String::len)
                .sum::<usize>();
        }
    }
    let frames = 29.0;
    report.push(("scrolling", full as f64 / frames, tiled as f64 / frames));
    let scroll = (full, tiled);
    // The same scroll in row tiles kept by document row, as the view cuts
    // Kitty's: only the rows that came into view go up.
    let mut by_row = ScrollTiler::new(16);
    let mut in_rows = 0usize;
    for k in 0..30u32 {
        let view = image::imageops::crop_imm(&page, 0, k * 54, width, height).to_image();
        let changed = by_row.update(
            &rich_art::Raster::from(view),
            cols,
            rows,
            CellPixels::DEFAULT,
            i64::from(k) * 3,
            0,
        );
        if k > 0 {
            in_rows += changed
                .iter()
                .filter_map(|&i| by_row.tiles().get(i))
                .filter_map(|t| t.picture.encode(Pixels::Kitty, t.cols, t.rows))
                .map(|e| e.len())
                .sum::<usize>();
        }
    }
    report.push(("scroll rows", full as f64 / frames, in_rows as f64 / frames));
    // A caret blinking on a still page, for 30 frames.
    let still = image::imageops::crop_imm(&page, 0, 0, width, height).to_image();
    let mut tiler = Tiler::default();
    tiler.update(&rich_art::Raster::from((still).clone()), cols, rows);
    let (mut full, mut tiled) = (0usize, 0usize);
    for k in 0..30u32 {
        let mut view = still.clone();
        if k % 2 == 0 {
            for y in 300..318 {
                for x in 400..402 {
                    view.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                }
            }
        }
        full += whole(&view, cols, rows);
        let changed = tiler.update(&rich_art::Raster::from((view).clone()), cols, rows);
        tiled += tiler
            .encode(&changed, Pixels::Kitty)
            .iter()
            .map(String::len)
            .sum::<usize>();
    }
    report.push(("caret", full as f64 / 30.0, tiled as f64 / 30.0));
    let caret = (full, tiled);
    eprintln!("case       whole B/frame  fps@4MB/s   tiled B/frame  fps@4MB/s");
    for (case, whole, tiles) in &report {
        eprintln!(
            "{case:<10} {whole:>13.0}  {:>9.1}   {tiles:>13.0}  {:>9.1}",
            fps(*whole),
            fps(*tiles)
        );
    }
    // A blinking caret is one tile: a small fraction of a frame.
    assert!(caret.1 * 50 < caret.0, "{caret:?}");
    // Scrolling moves every row: tiles cost about a whole frame, not more
    // than a tenth over.
    assert!(scroll.1 <= scroll.0 + scroll.0 / 10, "{scroll:?}");
    // In row tiles a scroll of three rows of thirty-six costs well under
    // a quarter of a frame.
    assert!(in_rows * 4 < scroll.0, "{in_rows} against {scroll:?}");
}
