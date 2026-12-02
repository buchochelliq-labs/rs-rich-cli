//! The stylesheet benchmark: how long a frame takes when every node on the
//! screen works out its style again against a large sheet.
//!
//!     cargo test --release -p rs-rich-intuituive --test sheet_bench -- --ignored --nocapture
//!
//! Each frame moves the focus, and every label asks about `:focus`, so each
//! one draws again and matches the sheet's colour rules. The benchmark is
//! ignored by default: timings mean something only in release builds. What
//! runs by default is a check that the scene styles what it says.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use intuituive::interact::{Event, Key};
use intuituive::prelude::*;

/// How many labels the scene has, and how many rules beyond the few that
/// match.
const LABELS: usize = 60;
const RULES: usize = 400;

fn sheet() -> String {
    let mut css = String::from(
        "label:focus { color: red; }\n\
         .row:odd { background: grey11; }\n\
         column > .row:hover { text-style: underline; }\n",
    );
    for i in 0..RULES {
        // Rules for classes no label has, with states and combinators, as
        // a large app's sheet has for its other screens.
        let _ = writeln!(
            css,
            ".pane{i} > .row:focus {{ color: #{:02x}{:02x}40; }} \
             #item{i}:hover {{ background: #20{:02x}20; }} \
             panel .card{i} label {{ text-style: bold; }}",
            i % 256,
            (i * 7) % 256,
            i % 256,
        );
    }
    css
}

fn app() -> App {
    assert!(intuituive::Stylesheet::parse(&sheet()).is_ok());
    App::new(|| {
        column(
            (0..LABELS)
                .map(|i| label(format!("row {i}")).class("row").focusable())
                .collect::<Vec<_>>(),
        )
    })
    .stylesheet(&sheet())
}

fn tab(driver: &mut intuituive::Driver) {
    driver.event(Event::Key(Key::parse("tab").expect("a key")));
    driver.update(Duration::ZERO);
    let _ = driver.render();
}

#[test]
fn the_scene_styles_the_focused_row() {
    let mut driver = app().driver(20, LABELS as u16);
    driver.update(Duration::ZERO);
    let _ = driver.render();
    tab(&mut driver);
    let screen = driver.screen();
    let style = screen.style(screen.cell(0, 1).style).cloned();
    assert_eq!(
        style.and_then(|s| s.color().map(|c| c.name.to_string())),
        Some("red".to_string())
    );
}

#[test]
#[ignore = "a benchmark: run it in release with --ignored"]
fn sheet_style_benchmark() {
    let frames = 2000;
    let mut driver = app().driver(20, LABELS as u16);
    driver.update(Duration::ZERO);
    let _ = driver.render();
    for _ in 0..50 {
        tab(&mut driver);
    }
    let start = Instant::now();
    for _ in 0..frames {
        tab(&mut driver);
    }
    let each = start.elapsed() / frames;
    println!(
        "sheet_bench: {LABELS} labels restyled against {} rules: {:.1} µs a frame",
        3 + RULES * 3,
        each.as_secs_f64() * 1e6
    );
}
