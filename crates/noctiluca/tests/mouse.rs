//! The mouse in the app, on intuiTUIve's driver over the scripted engine:
//! a click on a link or a field uses it as its hint would, the wheel
//! scrolls, the header's buttons and the address row work, the status
//! bar's keys run their actions, and the lists the app opens take clicks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use noctiluca::__private::engine::PageAction;
use noctiluca::__private::testing::FakeEngine;
use noctiluca::app::{Options, app};
use noctiluca::bookmarks::Bookmarks;
use noctiluca::config::{Config, Images, View};
use rich_intuituive::Driver;

fn snapshots() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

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
    engine
}

fn options(view: View, url: &str) -> Options {
    Options::default()
        .config(Config::default())
        .bookmarks(Bookmarks::default())
        .url(url)
        .view(view)
        .images(Images::Ansi)
}

fn screen(driver: &Driver) -> String {
    driver.screen().plain().join("\n")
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

/// Click the first place `text` shows on the screen, below the header.
fn click_page_text(driver: &mut Driver, text: &str) {
    let (column, row) = driver
        .screen()
        .plain()
        .iter()
        .enumerate()
        .skip(2)
        .find_map(|(row, line)| {
            let at = line.find(text)?;
            Some((rich::cells::cell_len(&line[..at]) as u16, row as u16))
        })
        .unwrap_or_else(|| panic!("no {text:?} on the page:\n{}", screen(driver)));
    driver.click(column + 1, row);
}

fn clicks(
    state: &std::sync::Arc<std::sync::Mutex<noctiluca::__private::testing::FakeState>>,
) -> usize {
    state
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter(|a| matches!(a, PageAction::Click(_)))
        .count()
}

#[test]
fn a_click_on_a_link_follows_it_and_the_header_goes_back_and_forward() {
    for view in [View::Reader, View::Projection] {
        let engine = engine();
        let state = engine.state.clone();
        let mut driver = app(Box::new(engine), options(view, "reader.html")).driver(80, 30);
        wait_for(&mut driver, "Tiny drifters");
        // Plain text takes no click.
        click_page_text(&mut driver, "Tiny drifters");
        assert_eq!(clicks(&state), 0, "{view:?}");
        click_page_text(&mut driver, "open sea");
        wait_for(&mut driver, "The second page");
        assert_eq!(clicks(&state), 1, "{view:?}");
        // The header's buttons: back, then forward.
        // (They stand in the address row, the header's second.)
        let header = driver.screen().plain()[1].clone();
        assert!(header.contains("◀ ▶ ↻"), "{header}");
        let back = rich::cells::cell_len(&header[..header.find('◀').unwrap()]) as u16;
        driver.click(back, 1);
        wait_for(&mut driver, "Tiny drifters");
        driver.click(back + 2, 1);
        wait_for(&mut driver, "You followed the link");
        // Reload keeps the page.
        driver.click(back + 4, 1);
        wait_for(&mut driver, "You followed the link");
    }
}

#[test]
fn the_wheel_scrolls_the_page() {
    let mut driver = app(
        Box::new(engine()),
        options(View::Projection, "article.html"),
    )
    .driver(80, 10);
    // The page itself, not the one-row projection drawn before it loads
    // (`row 1/1`), whose wheel would have nothing to scroll.
    wait(&mut driver, "the page", |d| {
        screen(d)
            .split("row 1/")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|total| total.parse::<usize>().ok())
            .is_some_and(|total| total > 1)
    });
    // Three rows a notch.
    driver.wheel(10, 4, 2);
    wait_for(&mut driver, "row 7/");
    driver.wheel(10, 4, -1);
    wait_for(&mut driver, "row 4/");
}

#[test]
fn a_click_on_a_field_gives_it_its_widget() {
    // In the projection, a field opens its widget in a box, as its hint
    // does; in reader mode the widget is in the page, and takes the click.
    let engine = engine();
    let state = engine.state.clone();
    let mut driver = app(Box::new(engine), options(View::Projection, "form.html")).driver(100, 40);
    wait_for(&mut driver, "Sign up");
    let before = screen(&driver);
    let row = before
        .lines()
        .position(|l| l.contains("Ada"))
        .unwrap_or_else(|| panic!("no name field:\n{before}"));
    let line = &before.lines().nth(row).unwrap().to_string();
    let column = rich::cells::cell_len(&line[..line.find("Ada").unwrap()]) as u16;
    driver.click(column, row as u16);
    wait(&mut driver, "the field's box", |d| {
        d.focused_name().is_some_and(|n| n != "page")
    });
    driver.press("end");
    driver.type_text(" Lovelace");
    driver.press("enter");
    wait(&mut driver, "the commit", |_| {
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::SetValue { value, .. } if value.ends_with("Lovelace")))
    });
}

#[test]
fn the_address_row_and_the_status_keys_take_clicks() {
    let mut driver = app(Box::new(engine()), options(View::Reader, "reader.html")).driver(100, 30);
    wait_for(&mut driver, "Tiny drifters");
    // The address row edits the address.
    driver.click(20, 1);
    wait_for(&mut driver, "Open: an address");
    driver.press("esc");
    // The status bar's keys: `r reader` switches the view.
    let keys = driver.screen().plain().last().unwrap().clone();
    let at = keys.find("r reader").unwrap_or_else(|| panic!("{keys}"));
    driver.click(rich::cells::cell_len(&keys[..at]) as u16 + 2, 29);
    wait(&mut driver, "the projection", |d| {
        d.screen().plain()[1].contains("PROJECTION")
    });
    // `F1 actions` opens the actions, and a click there runs one.
    assert!(driver.click_text("actions"));
    wait_for(&mut driver, "Find in page");
    assert!(driver.click_text("Find in page"));
    wait(&mut driver, "the find prompt", |d| {
        screen(d).contains("─ Find in page")
    });
}

#[test]
fn a_click_selects_a_bookmark_and_a_second_opens_it() {
    let mut driver = app(Box::new(engine()), options(View::Reader, "reader.html")).driver(100, 30);
    wait_for(&mut driver, "Tiny drifters");
    driver.press("m");
    click_page_text(&mut driver, "open sea");
    wait_for(&mut driver, "The second page");
    driver.press("m");
    driver.press("M");
    wait_for(&mut driver, "▸");
    let list = screen(&driver);
    // Two rows: the selected one is marked; click the other.
    let marked = list.lines().position(|l| l.contains('▸')).unwrap();
    let other = list
        .lines()
        .enumerate()
        .skip(marked.saturating_sub(1))
        .find(|(row, l)| *row != marked && l.contains("fixture.example"))
        .map(|(row, _)| row)
        .unwrap_or_else(|| panic!("one bookmark:\n{list}"));
    driver.click(10, other as u16);
    wait(&mut driver, "the other row selected", |d| {
        d.screen().plain()[other].contains('▸')
    });
    // A click on the selected row opens it.
    driver.click(10, other as u16);
    wait(&mut driver, "the list closed and a page opened", |d| {
        !screen(d).contains('▸')
    });
}

/// Hints are how links are followed: their labels and the "hints" badge
/// read at once in the theme, in both views. They are the theme's `hint`
/// role, made of its own values: "bold black on yellow" was the
/// terminal's black on its yellow, grey on mustard in some schemes.
#[test]
fn hint_labels_and_the_hints_badge_read_in_the_theme() {
    use rich_intuituive::design::{Role, contrast};
    let theme = rich_intuituive::Theme::tide_dark();
    let hint = theme.role(Role::Hint);
    let (ink, ground) = (hint.color().unwrap(), hint.bgcolor().unwrap());
    assert!(contrast(ink, ground).unwrap() >= 7.0);
    // (Neither is one of the terminal's 16 colours.)
    for colour in [ink, ground] {
        assert!(colour.get_truecolor().is_some() && !colour.is_system_defined());
    }
    let look = format!("[{}]", hint.definition());
    for view in [View::Reader, View::Projection] {
        let mut driver = app(Box::new(engine()), options(view, "reader.html"))
            .theme(theme.clone())
            .driver(100, 30);
        wait_for(&mut driver, "Tiny drifters");
        driver.press("f");
        wait_for(&mut driver, "type a label");
        let styled = rich_intuituive::testing::styled(&driver);
        // The link's label, and the badge on the status row.
        let label = styled
            .lines()
            .find(|l| l.contains("open sea"))
            .unwrap_or_else(|| panic!("{view:?}: {styled}"));
        assert!(
            label.contains(&format!("{look}\\[a][/]")),
            "{view:?}: {label}"
        );
        let status = styled.lines().find(|l| l.contains("type a label")).unwrap();
        assert!(
            status.contains(&format!("{look} hints [/]")),
            "{view:?}: {status}"
        );
        assert!(!styled.contains("black on yellow"), "{view:?}: {styled}");
    }
}

/// A reader form on a narrow terminal: a field keeps its columns
/// whatever its label's length. A label longer than the caption's column
/// stands above its field (it would otherwise take the row and leave the
/// field none); a short one shares the row.
#[test]
fn a_field_keeps_its_columns_under_any_label_on_a_narrow_terminal() {
    const SENTENCE: &str = "Your full legal name as it is on the passport";
    const PHRASE: &str = "Name of the traveller";
    fn relabel(value: &mut serde_json::Value, to: &str) {
        match value {
            serde_json::Value::String(text) if text.trim() == "Name" => {
                *text = format!("{to} ");
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(|v| relabel(v, to)),
            serde_json::Value::Object(map) => map.values_mut().for_each(|v| relabel(v, to)),
            _ => {}
        }
    }
    for label in [SENTENCE, PHRASE] {
        for width in [24u16, 30, 36, 40, 60, 100] {
            let engine = engine();
            {
                let mut state = engine.state.lock().unwrap();
                let form = state.pages.get_mut("form").unwrap();
                relabel(&mut form.dom, label);
                relabel(&mut form.ax, label);
            }
            let mut driver =
                app(Box::new(engine), options(View::Reader, "form.html")).driver(width, 30);
            wait_for(&mut driver, "Sign up");
            let start = &label[..9];
            wait_for(&mut driver, start);
            let rows = driver.screen().plain();
            let all = rows.join("\n");
            // The field is drawn, with its value.
            let at = rows
                .iter()
                .position(|row| row.contains("Ada"))
                .unwrap_or_else(|| panic!("no field for {label:?} at {width}:\n{all}"));
            let named = rows.iter().position(|row| row.contains(start)).unwrap();
            // Under its label, on a row of its own.
            assert!(named < at, "{width}:\n{all}");
            assert!(!rows[at].contains(start), "{width}: {}", rows[at]);
        }
    }
    // A short label shares the row with its field, as before.
    let mut driver = app(Box::new(engine()), options(View::Reader, "form.html")).driver(40, 30);
    wait_for(&mut driver, "Ada");
    let rows = driver.screen().plain();
    let name = rows.iter().find(|row| row.contains("Name")).unwrap();
    assert!(name.contains("Ada"), "{name}");
}
