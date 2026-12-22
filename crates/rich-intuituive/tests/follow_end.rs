//! `follow_end`: a scroll view that keeps to its end as content arrives,
//! until the reader scrolls up (#798), on `scroll` and `scroll_virtual`.

use std::cell::Cell;
use std::rc::Rc;

use intuituive::Axis;
use intuituive::prelude::*;
use intuituive::widget::{Canvas, DrawCx, MeasureCx};

/// The text of each row, without the bar's column.
fn rows(driver: &intuituive::Driver) -> Vec<String> {
    driver
        .screen()
        .plain()
        .iter()
        .map(|line| {
            let mut line: Vec<char> = line.chars().collect();
            line.pop();
            line.into_iter().collect::<String>().trim_end().to_string()
        })
        .collect()
}

/// The signals a test drives: the items, the last item's extra lines, and
/// whether the view follows.
#[derive(Clone, Copy)]
struct Knobs {
    len: Signal<usize>,
    extra: Signal<usize>,
    follow: Signal<bool>,
}

/// Item `i` of `len`: one line, and the last has `extra` more.
fn item(i: usize, knobs: Knobs) -> String {
    let mut text = format!("item {i}");
    if i + 1 == knobs.len.get() {
        for k in 0..knobs.extra.get() {
            text.push_str(&format!("\nitem {i} more {k}"));
        }
    }
    text
}

/// What the driven views are built over.
#[derive(Clone, Copy)]
enum View {
    Scroll,
    Virtual,
    Keyed,
}

fn app(view: View) -> (App, Rc<Cell<Option<Knobs>>>) {
    let out = Rc::new(Cell::new(None));
    let seen = out.clone();
    let app = App::new(move || {
        let knobs = Knobs {
            len: signal(3usize),
            extra: signal(0usize),
            follow: signal(true),
        };
        seen.set(Some(knobs));
        let node = match view {
            View::Scroll => scroll(text(move || {
                (0..knobs.len.get())
                    .map(|i| item(i, knobs))
                    .collect::<Vec<_>>()
                    .join("\n")
            })),
            View::Virtual | View::Keyed => {
                let node = scroll_virtual(
                    move || knobs.len.get(),
                    |_| 1,
                    move |i| text(move || item(i, knobs)),
                );
                if matches!(view, View::Keyed) {
                    node.item_key(|i| i as u64 * 7 + 1)
                } else {
                    node
                }
            }
        };
        node.follow_end_with(knobs.follow)
    });
    (app, out)
}

fn follows(view: View) {
    let (app, knobs) = app(view);
    let mut driver = app.driver(24, 5);
    driver.settle();
    let knobs = knobs.get().expect("the knobs");
    // It fits: the first item is on the first row.
    assert_eq!(rows(&driver)[0], "item 0", "{view:?}");
    // Items arrive: the last stays on the bottom row.
    for n in 5..=12 {
        knobs.len.set(n);
        driver.settle();
        assert_eq!(rows(&driver)[4], format!("item {}", n - 1), "{view:?}");
    }
    assert!(knobs.follow.get_untracked());
    // The last item grows: its last line is still on the bottom row.
    for extra in 1..=3 {
        knobs.extra.set(extra);
        driver.settle();
        assert_eq!(
            rows(&driver)[4],
            format!("item 11 more {}", extra - 1),
            "{view:?}"
        );
    }
    // A row up: it stops following, and new items do not move the view.
    driver.press("up");
    let before = rows(&driver);
    assert!(!knobs.follow.get_untracked(), "{view:?}");
    knobs.extra.set(0);
    knobs.len.set(20);
    driver.settle();
    assert_eq!(rows(&driver)[0], before[0], "{view:?}");
    assert!(!knobs.follow.get_untracked(), "{view:?}");
    // End follows again.
    driver.press("end");
    assert!(knobs.follow.get_untracked(), "{view:?}");
    knobs.len.set(21);
    driver.settle();
    assert_eq!(rows(&driver)[4], "item 20", "{view:?}");
    // The wheel up, then back down to the end, follows again.
    driver.wheel(2, 2, -1);
    assert!(!knobs.follow.get_untracked(), "{view:?}");
    knobs.len.set(22);
    driver.settle();
    assert_ne!(rows(&driver)[4], "item 21", "{view:?}");
    driver.wheel(2, 2, 5);
    assert!(knobs.follow.get_untracked(), "{view:?}");
    knobs.len.set(23);
    driver.settle();
    assert_eq!(rows(&driver)[4], "item 22", "{view:?}");
    // Setting the signal jumps back.
    driver.press("home");
    assert!(!knobs.follow.get_untracked(), "{view:?}");
    assert_eq!(rows(&driver)[0], "item 0", "{view:?}");
    knobs.follow.set(true);
    driver.settle();
    assert_eq!(rows(&driver)[4], "item 22", "{view:?}");
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            View::Scroll => "scroll",
            View::Virtual => "scroll_virtual",
            View::Keyed => "scroll_virtual with item_key",
        })
    }
}

#[test]
fn a_scroll_follows_its_end() {
    follows(View::Scroll);
}

#[test]
fn a_virtual_scroll_follows_its_end() {
    follows(View::Virtual);
}

#[test]
fn a_keyed_virtual_scroll_follows_its_end() {
    follows(View::Keyed);
}

#[test]
fn without_follow_end_nothing_changes() {
    let out = Rc::new(Cell::new(None));
    let seen = out.clone();
    let app = App::new(move || {
        let len = signal(3usize);
        seen.set(Some(len));
        scroll_virtual(move || len.get(), |_| 1, |i| label(format!("item {i}")))
    });
    let mut driver = app.driver(24, 5);
    driver.settle();
    let len = out.get().unwrap();
    len.set(30);
    driver.settle();
    assert_eq!(rows(&driver)[0], "item 0");
}

/// `reveal_item` brings an item of varied height to the top and stops
/// following; setting `follow` jumps back to the end.
#[test]
fn revealing_an_item_stops_following_until_asked_back() {
    type Signals = (Signal<bool>, Signal<Option<usize>>, Signal<usize>);
    let out: Rc<Cell<Option<Signals>>> = Rc::default();
    let built = out.clone();
    let app = App::new(move || {
        let (follow, target, len) = (signal(true), signal(None), signal(200usize));
        built.set(Some((follow, target, len)));
        scroll_virtual(
            move || len.get(),
            |_| 1,
            |i| {
                let lines: Vec<String> = (0..1 + i % 3).map(|l| format!("item {i}.{l}")).collect();
                label(lines.join("\n"))
            },
        )
        .follow_end_with(follow)
        .reveal_item(target)
    });
    let mut driver = app.driver(20, 5);
    driver.settle();
    let (follow, target, len) = out.get().unwrap();
    assert!(rows(&driver)[4].starts_with("item 199"));
    target.set(Some(50));
    driver.settle();
    assert_eq!(rows(&driver)[0], "item 50.0");
    assert!(!follow.get_untracked());
    assert_eq!(target.get_untracked(), None);
    // New items do not move it.
    len.set(210);
    driver.settle();
    assert_eq!(rows(&driver)[0], "item 50.0");
    follow.set(true);
    driver.settle();
    assert!(rows(&driver)[4].starts_with("item 209"));
}

/// Item `i` of a conversation: a row holding a paragraph narrower than
/// the view, and room beside it.
fn narrow_paragraph(i: usize) -> Node {
    row([
        label(format!(
            "item {i} says one two three four five six seven eight end{i}"
        ))
        .fixed(20),
        label("").flex(1),
    ])
    .auto()
}

/// A row is as tall as its children at the widths it gives them: text in
/// a child narrower than the row wraps to more rows, and the next node
/// starts below them (#1040).
#[test]
fn a_row_is_as_tall_as_its_narrower_childs_wrapped_text() {
    let app = App::new(|| column([narrow_paragraph(0), label("below").fixed(1)]));
    let mut driver = app.driver(60, 10);
    driver.settle();
    let rows: Vec<String> = driver
        .screen()
        .plain()
        .iter()
        .map(|line| line.trim_end().to_string())
        .collect();
    let end = rows
        .iter()
        .position(|r| r.contains("end0"))
        .unwrap_or_else(|| panic!("the paragraph's last row is cut: {rows:#?}"));
    assert_eq!(rows[end + 1], "below", "{rows:#?}");
}

/// Following its end, a virtual scroll shows the last row of its last
/// item when that item is a row whose text wraps in a narrower child.
#[test]
fn a_virtual_scroll_follows_to_the_last_wrapped_row_of_a_row() {
    let app = App::new(|| {
        scroll_virtual(|| 12, |_| 1, narrow_paragraph)
            .follow_end_with(signal(true))
            .flex(1)
    });
    let mut driver = app.driver(60, 8);
    driver.settle();
    let shown = rows(&driver);
    assert!(shown.iter().any(|r| r.contains("end11")), "{shown:#?}");
}

/// A leaf that counts how often it is measured.
struct Counted(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Widget for Counted {
    fn measure(&mut self, _cx: &MeasureCx, axis: Axis, _width: u16, _height: u16) -> u16 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match axis {
            Axis::Horizontal => 4,
            Axis::Vertical => 1,
        }
    }

    fn draw(&mut self, _cx: &mut DrawCx, _canvas: &mut Canvas) {}
}

#[test]
fn nested_centred_rows_measure_their_leaf_a_bounded_number_of_times() {
    // A row's height is measured from its children's widths. Placing them
    // across the row to find those widths measured each child's height as
    // well, then the height was measured again: twice per level, so 16
    // nested rows measured their one leaf 131,072 times.
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = count.clone();
    let app = App::new(move || {
        let mut node = widget(Counted(seen.clone()));
        for _ in 0..16 {
            node = row([node]).align_items(Align::Center);
        }
        column([node, text!("end")])
    });
    let mut driver = app.driver(80, 24);
    driver.settle();
    let measured = count.load(std::sync::atomic::Ordering::SeqCst);
    assert!(measured < 5_000, "the leaf was measured {measured} times");
}
