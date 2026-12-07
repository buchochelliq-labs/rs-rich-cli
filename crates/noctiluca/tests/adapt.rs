//! The terminal adaptations, each on a fixture page Chrome laid out
//! (`tests/fixtures/adapt.html` at 72 columns, a narrow terminal), with
//! the rule on and off: no browser needed. Every rule is generic: the
//! fixture is ordinary HTML, and nothing here names a site.

use noctiluca::__private::adapt::{Adapt, MAX_PICTURE_ROWS, Rule, decorative};
use noctiluca::__private::args::{Run, adapt_of, parse_args};
use noctiluca::__private::layout::{Line, Marks, Projection, project};
use noctiluca::__private::testing::snapshot_file;
use noctiluca::model::{Page, Revisions, build};

fn page(name: &str) -> Page {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/snapshots/{name}.json"));
    build(&snapshot_file(&path).unwrap(), &mut Revisions::new())
}

fn projected(page: &Page, columns: u16, adapt: Adapt) -> Projection {
    let marks = Marks {
        adapt,
        ..Marks::default()
    };
    project(page, columns, (8.0, 18.0), &marks)
}

fn lines(page: &Page, columns: u16, adapt: Adapt) -> Vec<String> {
    projected(page, columns, adapt)
        .lines
        .iter()
        .map(Line::plain)
        .collect()
}

/// The row a line containing `text` is on.
fn row_of(lines: &[String], text: &str) -> usize {
    lines
        .iter()
        .position(|l| l.contains(text))
        .unwrap_or_else(|| panic!("{text:?} not in {lines:#?}"))
}

fn only(rule: Rule) -> Adapt {
    Adapt::none().with(rule, true)
}

#[test]
fn decorative_pictures_drop_and_real_ones_stay() {
    let page = page("adapt");
    let size = |m: &noctiluca::model::Media| (m.rect.width as u32, m.rect.height as u32);
    let dropped: Vec<_> = page
        .media
        .iter()
        .filter(|m| decorative(m))
        .map(size)
        .collect();
    // A 1 x 1 pixel, and two icons marked decorative (alt="" and
    // aria-hidden); the 96 x 54 picture with alt="" is real and stays.
    assert_eq!(dropped, [(16, 16), (16, 16), (1, 1)]);
    let kept = |adapt| {
        projected(&page, 72, adapt)
            .regions
            .iter()
            .map(|r| size(&page.media[r.media]))
            .collect::<Vec<_>>()
    };
    let on = kept(only(Rule::DecorativeImages));
    assert!(on.contains(&(96, 54)), "{on:?}");
    assert!(!on.contains(&(16, 16)) && !on.contains(&(1, 1)), "{on:?}");
    assert!(kept(Adapt::none()).contains(&(16, 16)));
}

#[test]
fn navigation_collapses_to_a_row_on_a_narrow_terminal() {
    let page = page("adapt");
    let on = lines(&page, 72, only(Rule::CollapseNav));
    assert_eq!(on[0], "≡ Sections: News Sea Sky About");
    // The main column moves into the sidebar's columns.
    assert!(on.iter().any(|l| l.starts_with("Before the")), "{on:#?}");
    let off = lines(&page, 72, Adapt::none());
    assert!(off[0].starts_with("News "), "{off:#?}");
    assert!(off.iter().all(|l| !l.contains('≡')));
    // A wide terminal keeps its sidebar.
    assert!(
        lines(&page, 120, only(Rule::CollapseNav))
            .iter()
            .all(|l| !l.contains('≡'))
    );
}

#[test]
fn icon_buttons_read_as_their_name() {
    let page = page("adapt");
    let on = lines(&page, 72, only(Rule::IconButtons));
    // Narrow boxes: the compact faces, `[Share]`; the icon-only button
    // named "Settings" is its glyph, and keeps its name for hints.
    let row = &on[row_of(&on, "[Share]")];
    assert!(row.contains("[⚙]") && row.contains(" [Share]"), "{row:?}");
    assert_eq!(page.find("button", "Settings").len(), 1);
    let off = lines(&page, 72, Adapt::none());
    let row = &off[row_of(&off, "[Share]")];
    assert!(
        !row.contains("Settings") && row.contains("░░░░ [Share]"),
        "{row:?}"
    );
}

#[test]
fn tall_pictures_are_capped_and_what_is_under_moves_up() {
    let page = page("adapt");
    let tall = page
        .media
        .iter()
        .position(|m| m.alt == "A tall lighthouse")
        .unwrap();
    let rows = |adapt| {
        let p = projected(&page, 72, adapt);
        let region = p.regions.iter().find(|r| r.media == tall).unwrap().rows;
        let lines: Vec<String> = p.lines.iter().map(Line::plain).collect();
        (region, row_of(&lines, "Under the lighthouse."))
    };
    let (capped, under_capped) = rows(only(Rule::CapPictures));
    let (full, under_full) = rows(Adapt::none());
    assert_eq!(capped, MAX_PICTURE_ROWS);
    assert_eq!(full, 30);
    assert!(
        under_full - under_capped >= full - capped - 2,
        "{under_full} {under_capped}"
    );
}

#[test]
fn grids_snap_their_columns_to_the_cells() {
    let page = page("adapt");
    // At 72 columns this source grid has room for one 32-cell card track.
    // Its five 80 px tracks are too narrow, so cards stack in source order.
    let on = lines(&page, 72, only(Rule::SnapGrids));
    let labels = [
        "Card one",
        "Card two",
        "Card three",
        "Card four",
        "Card five",
    ];
    let card_rows: Vec<_> = labels
        .iter()
        .map(|label| {
            assert_eq!(on.iter().filter(|line| line.contains(label)).count(), 1);
            row_of(&on, label)
        })
        .collect();
    assert!(
        card_rows.windows(2).all(|rows| rows[0] < rows[1]),
        "{on:#?}"
    );
    let off = lines(&page, 72, Adapt::none());
    assert!(off[row_of(&off, "Card one")].contains("Card five"));
}

#[test]
fn a_picture_of_text_reads_as_its_text_when_asked() {
    let page = page("adapt");
    let banner = page
        .media
        .iter()
        .position(|m| m.alt == "Glow report")
        .unwrap();
    // Off by default: it changes what the page means.
    assert!(!Adapt::default().on(Rule::TextOverPictures));
    let regions = |adapt| projected(&page, 72, adapt).regions;
    assert!(regions(Adapt::default()).iter().any(|r| r.media == banner));
    let on = only(Rule::TextOverPictures);
    assert!(regions(on).iter().all(|r| r.media != banner));
    let text = lines(&page, 72, on);
    assert!(text.iter().any(|l| l.trim_end().ends_with("Glow report")));
}

#[test]
fn no_adapt_gives_the_faithful_projection() {
    let args =
        |list: &[&str]| match parse_args(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            .unwrap()
        {
            Run::Browse(args) => args,
            other => panic!("{other:?}"),
        };
    let page = page("adapt");
    let none = adapt_of(&args(&["--no-adapt", "adapt.html"]), Adapt::default()).unwrap();
    assert!(none.is_none());
    assert_eq!(
        projected(&page, 72, none),
        projected(&page, 72, Adapt::none())
    );
    assert_ne!(
        projected(&page, 72, none).lines,
        projected(&page, 72, Adapt::default()).lines
    );
    // One rule off, the others on.
    let some = adapt_of(
        &args(&["--adapt=-decorative-images,-collapse-nav", "adapt.html"]),
        Adapt::default(),
    )
    .unwrap();
    assert!(!some.on(Rule::DecorativeImages) && !some.on(Rule::CollapseNav));
    assert!(some.on(Rule::SnapGrids) && some.on(Rule::LiveTail));
    let collapsed = lines(&page, 72, some);
    assert!(collapsed.iter().all(|l| !l.contains('≡')));
}

#[test]
fn thumbnails_and_avatars_titled_beside_them_survive_the_decorative_rule() {
    // media-grid.html: its thumbnails (176 x 99) and comment avatars
    // (18 x 18) have alt="", titled by the text beside them; a 1 x 1
    // spacer and a 14 px aria-hidden icon are decorative.
    let page = page("media-grid");
    let size = |m: &noctiluca::model::Media| (m.rect.width as u32, m.rect.height as u32);
    let dropped: Vec<_> = page
        .media
        .iter()
        .filter(|m| decorative(m))
        .map(size)
        .collect();
    assert_eq!(
        dropped,
        [(14, 14), (1, 1)],
        "{:?}",
        page.media.iter().map(size).collect::<Vec<_>>()
    );
    let shown: Vec<_> = projected(&page, 100, only(Rule::DecorativeImages))
        .regions
        .iter()
        .map(|r| size(&page.media[r.media]))
        .collect();
    assert_eq!(
        shown.iter().filter(|s| **s == (176, 99)).count(),
        4,
        "{shown:?}"
    );
    assert_eq!(
        shown.iter().filter(|s| **s == (18, 18)).count(),
        3,
        "{shown:?}"
    );
    assert!(!shown.contains(&(1, 1)) && !shown.contains(&(14, 14)));
}
