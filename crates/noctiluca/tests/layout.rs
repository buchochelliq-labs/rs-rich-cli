//! Reader mode and the projection, on snapshots Chrome made of the
//! fixture pages: no browser needed.

use noctiluca::__private::layout::{Line, Marks, Piece, projection, reader};
use noctiluca::__private::testing::snapshot_file;
use noctiluca::model::{Page, Revisions, build};

/// The default rules with `captions` on, for the tests about that rule:
/// it is off unless asked for.
#[test]
fn a_picture_that_ended_with_nothing_to_show_takes_no_cells_or_reads_as_its_name() {
    let alt = "Boats at anchor";
    let shown = |change: &dyn Fn(&mut noctiluca::model::Media)| -> Vec<String> {
        let mut page = page("news");
        let media = page
            .media
            .iter_mut()
            .find(|m| m.alt.starts_with(alt))
            .unwrap();
        change(media);
        projection(&page, 100, (8.0, 18.0), &Marks::default())
            .iter()
            .map(Line::plain)
            .collect()
    };
    let boxes = |lines: &[String]| lines.iter().filter(|l| l.contains('░')).count();
    // Its load pending: the box is kept, named or not.
    let pending = shown(&|_| {});
    let nameless = shown(&|m| m.alt.clear());
    assert_eq!(nameless.len(), pending.len(), "{nameless:#?}");
    let rows = boxes(&nameless)
        - boxes(&shown(&|m| {
            m.alt.clear();
            m.rect.height = 0.0
        }));
    assert!(rows >= 3, "the fixture's picture is {rows} rows");
    // The load ended empty, and it has no name: no cell of it is left,
    // and its rows are given back.
    let gone = shown(&|m| {
        m.alt.clear();
        m.empty = true;
    });
    assert_eq!(boxes(&gone), boxes(&nameless) - rows, "{gone:#?}");
    assert!(gone.len() + rows <= pending.len() + 1, "{gone:#?}");
    assert!(!gone.iter().any(|l| l.contains(alt)));
    // With a name: the name, once, in no box.
    let named = shown(&|m| m.empty = true);
    assert_eq!(boxes(&named), boxes(&nameless) - rows, "{named:#?}");
    assert_eq!(named.iter().filter(|l| l.contains(alt)).count(), 1);
    assert!(named.len() < pending.len(), "{named:#?}");
}

fn captions() -> Marks {
    use noctiluca::__private::adapt::{Adapt, Rule};
    Marks {
        adapt: Adapt::default().with(Rule::Captions, true),
        ..Marks::default()
    }
}

fn page(name: &str) -> Page {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/snapshots/{name}.json"));
    build(&snapshot_file(&path).unwrap(), &mut Revisions::new())
}

fn text_of(pieces: &[Piece]) -> Vec<String> {
    let mut out = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Text(lines) => out.extend(lines.iter().map(Line::plain)),
            Piece::Media { index, rows } => out.push(format!("<media {index} x{rows}>")),
            Piece::Controls(c) => out.push(format!("<controls {c:?}>")),
            Piece::Player(i) => out.push(format!("<player {i}>")),
        }
    }
    out
}

#[test]
fn reader_mode_reads_a_docs_page_with_its_code_as_text() {
    let lines = text_of(&reader(&page("docs"), 80, &Marks::default()));
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    assert!(at("Struct glow::Lamp") < at("Method new"));
    // Code keeps its lines and indentation, as text to copy.
    assert!(
        lines.contains(&"▏pub fn new(brightness: u8) -> Lamp {".to_string()),
        "{lines:#?}"
    );
    assert!(
        lines.contains(&"▏    Lamp { brightness, lit: false }".to_string()),
        "{lines:#?}"
    );
    assert!(at("Field") < at("brightness │ u8"));
}

#[test]
fn reader_mode_reads_an_article_with_its_image_inline() {
    let pieces = reader(&page("article"), 80, &Marks::default());
    let lines = text_of(&pieces);
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    // The picture, then its name under it as a caption.
    assert!(at("The glowing coast") < at("<media 0"));
    assert_eq!(at("image: Blue waves at night"), at("<media 0") + 1);
    assert!(at("image: Blue waves at night") < at("Last night the bay lit up blue"));
}

#[test]
fn the_projection_keeps_columns_side_by_side() {
    // page.html's two sections sit in a flex row.
    let lines: Vec<String> = projection(&page("page"), 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let row = lines.iter().find(|l| l.contains("Where it lives")).unwrap();
    assert!(row.contains("Escape test"), "not side by side: {lines:#?}");
    let left = row.find("Where it lives").unwrap();
    let right = row.find("Escape test").unwrap();
    assert!(left < right);
}

#[test]
fn the_projection_never_puts_two_texts_in_one_cell_and_keeps_reading_order() {
    for name in ["reader", "docs", "article", "form", "page"] {
        let page = page(name);
        let lines = projection(&page, 100, (8.0, 18.0), &Marks::default());
        let text: Vec<String> = lines.iter().map(Line::plain).collect();
        // Every block's text is there, in the order Chrome laid it out
        // (top first) within the page's single column of headings.
        let headings: Vec<String> = page
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, noctiluca::model::BlockKind::Heading(_)))
            .map(|b| b.text().replace('\n', " "))
            .collect();
        let mut last = 0;
        for heading in &headings {
            let first_word = heading.split(' ').next().unwrap();
            let at = text
                .iter()
                .position(|l| l.contains(first_word))
                .unwrap_or_else(|| panic!("{name}: {heading}"));
            assert!(
                at >= last || name == "page",
                "{name}: {heading} out of order"
            );
            last = at;
        }
        // No line is wider than the canvas.
        assert!(lines.iter().all(|l| l.width() <= 100), "{name}");
    }
}

/// A page of one paragraph saying `text`, at `y` CSS pixels down, 80 pixels
/// wide (ten cells of 8).
fn one_paragraph(text: &str, y: f64) -> Page {
    use noctiluca::__private::engine::Rect;
    use noctiluca::model::{Block, BlockKind, Run};
    let mut page = page("reader");
    let mut block = page
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Paragraph)
        .cloned()
        .unwrap();
    block.runs = vec![Run::plain(text)];
    block.rect = Rect::new(0.0, y, 80.0, 18.0);
    block.frame = block.rect;
    page.blocks = vec![Block { ..block }];
    page.media.clear();
    page
}

#[test]
fn a_combining_mark_at_the_edge_joins_its_letter() {
    // Ten letters fill the ten columns; the accent is the tenth's.
    let page = one_paragraph("abcdefghij\u{0301}", 0.0);
    let lines = projection(&page, 10, (8.0, 18.0), &Marks::default());
    assert_eq!(lines[0].plain(), "abcdefghij\u{0301}");
    // Away from the edge it stays on its letter too.
    let page = one_paragraph("ae\u{0301}x", 0.0);
    let lines = projection(&page, 10, (8.0, 18.0), &Marks::default());
    assert_eq!(lines[0].plain(), "ae\u{0301}x");
}

#[test]
fn a_block_far_down_the_page_does_not_grow_the_projection() {
    // Thirty million pixels down: about 1.7 million rows at 18 pixels.
    let page = one_paragraph("far away", 30_000_000.0);
    let lines = projection(&page, 10, (8.0, 18.0), &Marks::default());
    assert!(lines.len() <= 300, "{} rows", lines.len());
    assert_eq!(lines.last().unwrap().plain(), "far away");
}

#[test]
fn a_tables_rank_column_keeps_each_rank_beside_its_title() {
    // rank-table.html, reduced from Hacker News: from rank 10 the rank is
    // wider than its narrow right-aligned cell. It must not wrap its period
    // onto a row of its own, and each rank stays on its title's row, even
    // where rounding puts a story's subtext and the next story on one row.
    let lines: Vec<String> = projection(&page("rank-table"), 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let titles = [
        (1, "Lanterns on the harbour wall"),
        (9, "How the quay was rebuilt"),
        (10, "Counting stars over the lighthouse"),
        (11, "Ten years of shore lights"),
        (12, "A history of the old pier"),
    ];
    for (rank, title) in titles {
        let row = lines
            .iter()
            .find(|l| l.contains(title))
            .unwrap_or_else(|| panic!("{title}: {lines:#?}"));
        assert!(
            row.trim_start().starts_with(&format!("{rank}. ")),
            "rank {rank} not beside its title: {lines:#?}"
        );
    }
    // No row holds a lone period.
    assert!(!lines.iter().any(|l| l.trim() == "."), "{lines:#?}");
}

#[test]
fn a_snapped_grid_item_keeps_its_links_readable() {
    // narrow-grid.html, reduced from Wikipedia's header: snapping the grid
    // to equal columns narrows its last item. Its links keep their words,
    // never one letter to a row.
    let lines: Vec<String> = projection(&page("narrow-grid"), 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let text = lines.join("\n");
    for word in ["Donate", "Create", "account", "Log"] {
        assert!(
            lines
                .iter()
                .any(|l| l.split_whitespace().any(|w| w == word)),
            "{word} broken: {text}"
        );
    }
    let short = lines
        .iter()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && t.chars().count() <= 2
        })
        .count();
    assert_eq!(short, 0, "one-letter rows: {text}");
}

#[test]
fn a_captioned_picture_still_loading_shows_its_alt_text_once() {
    // With the captions rule, a picture with no caption of its own gets
    // "Image: alt" under it; its box, until the picture comes, no longer
    // says the alt text too (The Guardian's pictures showed it twice).
    let alt = "Boats at anchor";
    let shown = |marks: &Marks| -> Vec<String> {
        projection(&page("news"), 100, (8.0, 18.0), marks)
            .iter()
            .map(Line::plain)
            .collect()
    };
    let lines = shown(&captions());
    let count = lines.iter().filter(|l| l.contains(alt)).count();
    assert!(
        lines.iter().any(|l| l.contains(&format!("Image: {alt}"))),
        "no caption: {lines:#?}"
    );
    assert_eq!(count, 1, "alt text shown {count} times: {lines:#?}");
    // By default no line of ours: the alt text stands in the picture's
    // box, once, until the picture is drawn over it.
    let lines = shown(&Marks::default());
    assert!(!lines.iter().any(|l| l.contains("Image:")), "{lines:#?}");
    let count = lines.iter().filter(|l| l.contains(alt)).count();
    assert_eq!(count, 1, "alt text shown {count} times: {lines:#?}");
    // In the box: placeholder rows above and under it.
    let at = lines.iter().position(|l| l.contains(alt)).unwrap();
    assert!(lines[at - 1].contains('░') && lines[at + 2].contains('░'));
}

#[test]
fn a_tables_rows_keep_their_order_among_blocks_on_the_same_terminal_row() {
    // Rows a few pixels apart round to one terminal row; their cells
    // alternate between the right and the left, with paragraphs between
    // them. The reading order must stay one total order (the sort used to
    // compare a table's rows by index but everything else by position,
    // which is not transitive and can make the sort panic), and every row
    // must come after the one before it.
    use noctiluca::__private::engine::Rect;
    use noctiluca::model::{BlockKind, Cell, Run, Table};
    let mut page = page("reader");
    let template = page
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Paragraph)
        .cloned()
        .unwrap();
    let rows: Vec<Vec<Cell>> = (0..40)
        .map(|i| {
            let x = if i % 2 == 0 { 400.0 } else { 0.0 };
            vec![Cell {
                runs: vec![Run::plain(format!("row{i:02}"))],
                header: false,
                rect: Rect::new(x, 4.0 * i as f64, 60.0, 4.0),
                ground: None,
            }]
        })
        .collect();
    let mut table = template.clone();
    table.kind = BlockKind::Table(Table {
        caption: String::new(),
        rows,
    });
    table.rect = Rect::new(0.0, 0.0, 480.0, 160.0);
    table.frame = table.rect;
    let mut blocks = vec![table];
    for i in 0..20 {
        let mut paragraph = template.clone();
        paragraph.runs = vec![Run::plain(format!("para{i:02}"))];
        paragraph.rect = Rect::new(200.0, 8.0 * i as f64 + 2.0, 60.0, 4.0);
        paragraph.frame = paragraph.rect;
        blocks.push(paragraph);
    }
    page.media.clear();
    let render = |blocks: Vec<_>| {
        let mut page = page.clone();
        page.blocks = blocks;
        projection(&page, 120, (8.0, 18.0), &Marks::default())
            .iter()
            .map(Line::plain)
            .collect::<Vec<String>>()
    };
    let lines = render(blocks.clone());
    let text = lines.join("\n");
    // One total order reads the same wherever the table sits among the
    // paragraphs (paragraphs at one position keep their document order).
    for at in [10, 20] {
        let mut moved = blocks.clone();
        let table = moved.remove(0);
        moved.insert(at, table);
        assert_eq!(render(moved).join("\n"), text, "order depends on the input");
    }
    // Rows sharing a terminal row may share a line, in any column; a row is
    // never on a line above the row before it.
    let mut last = 0;
    for i in 0..40 {
        let name = format!("row{i:02}");
        let at = lines
            .iter()
            .position(|line| line.contains(&name))
            .unwrap_or_else(|| panic!("{name} missing: {text}"));
        assert!(at >= last, "{name} above the row before it: {text}");
        last = at;
    }
}

#[test]
fn a_cell_belongs_to_the_control_its_span_is() {
    use noctiluca::__private::layout::{Line, Span, control_at};
    let link = Span {
        control: Some(3),
        ..Span::new("open sea", "underline")
    };
    let line = Line {
        spans: vec![Span::new("the ", ""), link, Span::new(" — 海", "")],
    };
    assert_eq!(control_at(&line, 3), None);
    assert_eq!(
        (control_at(&line, 4), control_at(&line, 11)),
        (Some(3), Some(3))
    );
    assert_eq!(control_at(&line, 12), None);
    // Wide characters count their cells; past the end is nothing.
    assert_eq!(control_at(&line, 16), None);
    assert_eq!(control_at(&line, 40), None);
}

/// The page in `tests/fixtures/caption-grid.html` as Chrome lays it out
/// at 800 CSS pixels (100 columns): a grid of a wide story (528 pixels)
/// and a narrow one (264), the wide one's picture 297 pixels tall with
/// long alt text and no caption of the page's.
fn caption_grid() -> Page {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/caption-grid.html",
        "Caption grid fixture",
        800.0,
        400.0,
    );
    let body = p.body();
    let row = p.element(
        body,
        "DIV",
        &[("class", "row")],
        &[("display", "grid")],
        Some(Rect::new(0.0, 0.0, 800.0, 333.0)),
    );
    let lead = p.element(
        row,
        "DIV",
        &[("class", "lead")],
        &[],
        Some(Rect::new(0.0, 0.0, 528.0, 333.0)),
    );
    p.image(
        lead,
        "file:///noctiluca/fixtures/media/harbour.jpg",
        "Boats rest in the harbour at dusk while the tide turns and the first lights of the town come on along the sea wall",
        Rect::new(0.0, 0.0, 528.0, 297.0),
    );
    let h2 = p.element(
        lead,
        "H2",
        &[],
        &[("font-weight", "700")],
        Some(Rect::new(0.0, 297.0, 528.0, 36.0)),
    );
    p.text(
        h2,
        "The harbour at night",
        Rect::new(0.0, 306.0, 190.0, 18.0),
    );
    let side = p.element(
        row,
        "DIV",
        &[("class", "side")],
        &[],
        Some(Rect::new(536.0, 0.0, 264.0, 80.0)),
    );
    let h3 = p.element(
        side,
        "H3",
        &[],
        &[("font-weight", "700")],
        Some(Rect::new(536.0, 0.0, 264.0, 18.0)),
    );
    p.text(h3, "Tides this week", Rect::new(536.0, 0.0, 130.0, 18.0));
    let para = p.element(
        side,
        "P",
        &[],
        &[],
        Some(Rect::new(536.0, 34.0, 264.0, 36.0)),
    );
    p.text(
        para,
        "High water comes an hour later each day.",
        Rect::new(536.0, 34.0, 250.0, 36.0),
    );
    let under = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(0.0, 349.0, 800.0, 18.0)),
    );
    p.text(under, "Under the row.", Rect::new(0.0, 349.0, 110.0, 18.0));
    build(&p.snapshot(), &mut Revisions::new())
}

#[test]
fn a_pictures_caption_in_a_narrowed_grid_item_wraps_and_shows_in_full() {
    let page = caption_grid();
    let lines: Vec<String> = projection(&page, 100, (8.0, 18.0), &captions())
        .iter()
        .map(Line::plain)
        .collect();
    // The caption's words, in order, over as many rows as it takes: none
    // cut at the narrowed item's edge.
    let caption: String = lines
        .iter()
        .filter(|l| !l.contains('░'))
        .map(|l| l.split("  ").next().unwrap_or_default().trim())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        caption.contains(
            "Image: Boats rest in the harbour at dusk while the tide turns and the first \
             lights of the town come on along the sea wall"
        ),
        "{lines:#?}"
    );
    // The story beside it keeps its column, and what is under the row
    // comes after the caption.
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    assert!(at("Tides this week") < at("sea wall"));
    assert!(at("sea wall") < at("Under the row."));
}

/// The page in `tests/fixtures/gaps.html` as Chrome lays it out at 800
/// CSS pixels: a header, an empty 216-pixel ad slot, the first story, a
/// sidebar of six links beside one short paragraph, an empty 180-pixel
/// spacer, and a last paragraph.
fn gaps() -> Page {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/gaps.html",
        "Gaps fixture",
        800.0,
        700.0,
    );
    let body = p.body();
    let header = p.element(
        body,
        "HEADER",
        &[],
        &[("display", "flex")],
        Some(Rect::new(0.0, 0.0, 800.0, 36.0)),
    );
    let menu = p.element(
        header,
        "A",
        &[("href", "#menu")],
        &[("display", "inline")],
        Some(Rect::new(8.0, 9.0, 80.0, 18.0)),
    );
    p.text(menu, "Open menu", Rect::new(8.0, 9.0, 80.0, 18.0));
    let live = p.element(
        header,
        "A",
        &[("href", "#live")],
        &[("display", "inline")],
        Some(Rect::new(704.0, 9.0, 88.0, 18.0)),
    );
    p.text(live, "Watch Live", Rect::new(704.0, 9.0, 88.0, 18.0));
    p.element(
        body,
        "DIV",
        &[("class", "slot")],
        &[],
        Some(Rect::new(0.0, 36.0, 800.0, 216.0)),
    );
    let h2 = p.element(
        body,
        "H2",
        &[],
        &[("font-weight", "700")],
        Some(Rect::new(0.0, 270.0, 800.0, 18.0)),
    );
    p.text(h2, "The first story", Rect::new(0.0, 270.0, 140.0, 18.0));
    let para = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(0.0, 306.0, 800.0, 18.0)),
    );
    p.text(
        para,
        "Its first paragraph.",
        Rect::new(0.0, 306.0, 150.0, 18.0),
    );
    let columns = p.element(
        body,
        "DIV",
        &[("class", "columns")],
        &[("display", "flex")],
        Some(Rect::new(0.0, 342.0, 800.0, 108.0)),
    );
    let aside = p.element(
        columns,
        "ASIDE",
        &[],
        &[],
        Some(Rect::new(0.0, 342.0, 200.0, 108.0)),
    );
    for (k, name) in ["One", "Two", "Three", "Four", "Five", "Six"]
        .iter()
        .enumerate()
    {
        let y = 342.0 + 18.0 * k as f64;
        let href = format!("#{k}");
        let item = p.element(
            aside,
            "LI",
            &[],
            &[("display", "list-item")],
            Some(Rect::new(0.0, y, 200.0, 18.0)),
        );
        let a = p.element(
            item,
            "A",
            &[("href", href.as_str())],
            &[("display", "inline")],
            Some(Rect::new(0.0, y, 40.0, 18.0)),
        );
        p.text(a, name, Rect::new(0.0, y, 40.0, 18.0));
    }
    let main = p.element(
        columns,
        "MAIN",
        &[],
        &[],
        Some(Rect::new(200.0, 342.0, 600.0, 34.0)),
    );
    let beside = p.element(
        main,
        "P",
        &[],
        &[],
        Some(Rect::new(200.0, 342.0, 600.0, 18.0)),
    );
    p.text(
        beside,
        "Beside the sidebar.",
        Rect::new(200.0, 342.0, 150.0, 18.0),
    );
    p.element(
        body,
        "DIV",
        &[("class", "spacer")],
        &[],
        Some(Rect::new(0.0, 450.0, 800.0, 180.0)),
    );
    let last = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(0.0, 646.0, 800.0, 18.0)),
    );
    p.text(
        last,
        "After the spacer.",
        Rect::new(0.0, 646.0, 140.0, 18.0),
    );
    build(&p.snapshot(), &mut Revisions::new())
}

#[test]
fn rows_blank_in_every_column_collapse_and_rows_beside_a_sidebar_stay() {
    use noctiluca::__private::adapt::{Adapt, Rule};
    let page = gaps();
    let lines_with = |marks: &Marks| -> Vec<String> {
        projection(&page, 100, (8.0, 18.0), marks)
            .iter()
            .map(Line::plain)
            .collect()
    };
    let lines = lines_with(&Marks::default());
    let at = |lines: &[String], text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    // The empty ad slot and the spacer take one blank row each.
    assert_eq!(
        at(&lines, "The first story"),
        at(&lines, "Open menu") + 2,
        "{lines:#?}"
    );
    assert_eq!(
        at(&lines, "After the spacer"),
        at(&lines, "Six") + 2,
        "{lines:#?}"
    );
    // The paragraph beside the sidebar stays on the sidebar's first row,
    // and the sidebar keeps its six rows, though only one has main text.
    assert_eq!(
        at(&lines, "Beside the sidebar"),
        at(&lines, "One"),
        "{lines:#?}"
    );
    assert_eq!(at(&lines, "Six"), at(&lines, "One") + 5);
    // Off, the rows stay where Chrome put them.
    let faithful = lines_with(&Marks {
        adapt: Adapt::default().with(Rule::CollapseGaps, false),
        ..Marks::default()
    });
    assert!(
        at(&faithful, "The first story") >= at(&faithful, "Open menu") + 12,
        "{faithful:#?}"
    );
}

/// An encyclopedia's section: paragraphs of 26 px lines set 7 px apart
/// (`margin: 0.5em 0`), a block quote indented 32 px between them, and a
/// list of links with no margins. Chrome's margins are less than a row:
/// rounded, the paragraphs ran together and the quote lost its indent.
fn paragraphs() -> noctiluca::model::SourcePage {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/paragraphs.html",
        "Paragraphs fixture",
        960.0,
        700.0,
    );
    let body = p.body();
    let section = p.element(
        body,
        "SECTION",
        &[],
        &[],
        Some(Rect::new(24.0, 100.0, 912.0, 400.0)),
    );
    let para = |p: &mut PageBuilder, parent: usize, x: f64, y: f64, text: &str| {
        let el = p.element(
            parent,
            "P",
            &[],
            &[],
            Some(Rect::new(x, y, 936.0 - x, 26.0)),
        );
        p.text(
            el,
            text,
            Rect::new(x, y + 4.5, 8.0 * text.len() as f64, 17.0),
        );
    };
    para(
        &mut p,
        section,
        24.0,
        100.0,
        "The first paragraph says where the light comes from.",
    );
    // A figure the section floats at its right, as an article's
    // pictures are: its container's flow is stacked by the terminal's
    // rows (figure-flow), which must keep the quote's indent. Chrome
    // set it lower than the text after it in the page's order.
    let figure = p.element(
        section,
        "FIGURE",
        &[],
        &[("float", "right")],
        Some(Rect::new(736.0, 400.0, 200.0, 90.0)),
    );
    p.image(
        figure,
        "glow.png",
        "A glowing jelly",
        Rect::new(736.0, 400.0, 200.0, 72.0),
    );
    let caption = p.element(
        figure,
        "FIGCAPTION",
        &[],
        &[],
        Some(Rect::new(736.0, 472.0, 200.0, 18.0)),
    );
    p.text(caption, "A jelly", Rect::new(736.0, 472.0, 56.0, 17.0));
    para(
        &mut p,
        section,
        24.0,
        133.0,
        "The second paragraph, a margin under it, describes it in a journal:",
    );
    let quote = p.element(
        section,
        "BLOCKQUOTE",
        &[],
        &[("overflow-y", "hidden"), ("overflow-x", "hidden")],
        Some(Rect::new(24.0, 166.0, 912.0, 94.0)),
    );
    let inner = p.element(
        quote,
        "P",
        &[],
        &[],
        Some(Rect::new(56.0, 174.0, 848.0, 78.0)),
    );
    p.text(
        inner,
        "While sailing on one very dark night, the sea presented a wonderful and most \
         beautiful spectacle. There was a fresh breeze, and every part of the surface, \
         which during the day is seen as foam, now glowed with a pale light.",
        Rect::new(56.0, 178.5, 840.0, 69.0),
    );
    para(
        &mut p,
        section,
        24.0,
        267.0,
        "The paragraph after the quote goes on with what was observed next.",
    );
    let list = p.element(
        section,
        "UL",
        &[],
        &[],
        Some(Rect::new(24.0, 300.0, 912.0, 52.0)),
    );
    for (k, name) in ["Light", "Chemistry"].iter().enumerate() {
        let y = 300.0 + 26.0 * k as f64;
        let item = p.element(
            list,
            "LI",
            &[],
            &[("display", "list-item")],
            Some(Rect::new(48.0, y, 888.0, 26.0)),
        );
        let a = p.element(
            item,
            "A",
            &[("href", "#x")],
            &[("display", "inline")],
            Some(Rect::new(48.0, y + 4.5, 80.0, 17.0)),
        );
        p.text(a, name, Rect::new(48.0, y + 4.5, 80.0, 17.0));
    }
    noctiluca::model::build_source(&p.snapshot(), &mut Revisions::new())
}

#[test]
fn paragraphs_keep_a_blank_row_between_them_and_a_quote_its_indent() {
    // As the app lays a page out: with the source's relationships.
    let source = paragraphs();
    let lines: Vec<String> =
        noctiluca::__private::layout::project_source(&source, 120, (8.0, 18.0), &Marks::default())
            .lines
            .iter()
            .map(Line::plain)
            .collect();
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    let column = |text: &str| lines[at(text)].find(text).unwrap();
    // One blank row between paragraphs, as the page's margins say.
    let (first, second) = (at("The first paragraph"), at("The second paragraph"));
    let (quote, after) = (at("While sailing"), at("The paragraph after"));
    // The figure, after the first paragraph in the page's order, keeps
    // its place in the section's stack (it was sorted by Chrome's
    // pixels, under everything the stack had moved down), a blank row
    // on each side.
    let (picture, caption) = (at("A glowing jelly") - 1, at("A jelly"));
    assert_eq!(picture, first + 2, "{lines:#?}");
    assert_eq!(second, caption + 2, "{lines:#?}");
    assert_eq!(quote, second + 2, "{lines:#?}");
    assert!(
        lines[after - 1].trim().is_empty() && !lines[after - 2].trim().is_empty(),
        "{lines:#?}"
    );
    // The quote is indented as the page indents it: four cells.
    assert_eq!(
        column("While sailing"),
        column("The second paragraph") + 4,
        "{lines:#?}"
    );
    // A list's items, with no margins, stay a row apart, indented.
    assert_eq!(at("Chemistry"), at("Light") + 1, "{lines:#?}");
    assert_eq!(
        column("Light"),
        column("The second paragraph") + 3,
        "{lines:#?}"
    );
}

/// A page's tab bar (`Read`, `Edit`, `View history`, then `Save` a
/// little lower) and a masthead whose logo is a two-row picture named
/// longer than its box. Chrome's boxes are a little narrower than the
/// terminal's cells for the same words.
fn runs() -> noctiluca::model::SourcePage {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/runs.html",
        "Runs fixture",
        960.0,
        400.0,
    );
    let body = p.body();
    let bar = p.element(
        body,
        "UL",
        &[],
        &[("display", "flex")],
        Some(Rect::new(700.0, 134.0, 260.0, 32.0)),
    );
    for (name, x, w) in [
        ("Read", 707.0, 33.0),
        ("Edit", 757.0, 24.0),
        ("View history", 797.0, 75.0),
    ] {
        let item = p.element(
            bar,
            "LI",
            &[],
            &[("display", "list-item")],
            Some(Rect::new(x, 134.0, w, 32.0)),
        );
        let a = p.element(
            item,
            "A",
            &[("href", "#tab")],
            &[("display", "inline-flex")],
            Some(Rect::new(x, 134.0, w, 32.0)),
        );
        p.text(a, name, Rect::new(x, 142.0, w, 16.0));
    }
    let save = p.element(
        body,
        "A",
        &[("href", "#save")],
        &[("display", "inline")],
        Some(Rect::new(896.0, 150.0, 32.0, 16.0)),
    );
    p.text(save, "Save", Rect::new(896.0, 150.0, 32.0, 16.0));
    p.image(
        body,
        "logo.svg",
        "British Broadcasting Corporation",
        Rect::new(410.0, 20.0, 140.0, 40.0),
    );
    noctiluca::model::build_source(&p.snapshot(), &mut Revisions::new())
}

#[test]
fn a_short_run_of_text_and_a_logos_name_are_not_split_over_rows() {
    let source = runs();
    let lines: Vec<String> =
        noctiluca::__private::layout::project_source(&source, 120, (8.0, 18.0), &Marks::default())
            .lines
            .iter()
            .map(Line::plain)
            .collect();
    // `View history` keeps its words on one row: `Save`, a short text
    // with free cells after it, moves along a cell.
    let row = lines
        .iter()
        .find(|l| l.contains("Read"))
        .unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(row.contains("View history Save"), "{lines:#?}");
    // The logo's name is one row, cut with `…` to its box.
    let logo: Vec<&String> = lines.iter().filter(|l| l.contains("British")).collect();
    assert_eq!(logo.len(), 1, "{lines:#?}");
    assert!(logo[0].contains("British Broadcast"), "{lines:#?}");
    assert!(
        !lines
            .iter()
            .any(|l| l.trim_start().starts_with("Broadcasting")),
        "{lines:#?}"
    );
}

#[test]
fn stacked_pictures_keep_one_blank_row_between_them() {
    // Three panels' pictures one under another: 4 pixels apart, 10 apart
    // and touching. Each rounds to no row; as cells they ran into one
    // grey block.
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new("file:///noctiluca/panels.html", "Panels", 800.0, 700.0);
    let body = p.body();
    let mut y = 20.0;
    for (name, gap) in [("a", 4.0), ("b", 10.0), ("c", 0.0), ("d", 0.0)] {
        p.image(
            body,
            &format!("{name}.png"),
            "",
            Rect::new(40.0, y, 320.0, 90.0),
        );
        y += 90.0 + gap;
    }
    // A picture beside another is on its rows, not a row under.
    p.image(body, "e.png", "", Rect::new(400.0, 20.0, 320.0, 90.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let boxed: Vec<bool> = lines.iter().map(|l| l.contains('░')).collect();
    let first = boxed.iter().position(|b| *b).unwrap();
    let expected = [
        true, true, true, true, true, false, true, true, true, true, true, false, true, true, true,
        true, true, false, true, true, true, true, true,
    ];
    assert_eq!(&boxed[first..], &expected[..], "{lines:#?}");
    let wide = lines[first].matches('░').count();
    assert_eq!(wide, 80, "two pictures side by side: {lines:#?}");
}

#[test]
fn a_side_columns_picture_is_capped_like_any_picture() {
    // The fixture's side column holds a picture 320 pixels tall: 18 rows
    // of 18 pixels. Capped, it takes 14, whether its column is in the
    // flow, sticky or fixed.
    use noctiluca::__private::adapt::MAX_PICTURE_ROWS;
    for position in ["static", "sticky", "fixed"] {
        let lines: Vec<String> = projection(
            &beside_a_sidebar(position),
            100,
            (8.0, 18.0),
            &Marks::default(),
        )
        .iter()
        .map(Line::plain)
        .collect();
        let rows = lines.iter().filter(|l| l.contains('░')).count();
        assert!(
            (3..=MAX_PICTURE_ROWS).contains(&rows),
            "{position}: {rows} rows: {lines:#?}"
        );
    }
}

/// A main column whose code takes fewer rows than its box (a tall line
/// height), beside a sidebar (`position`) holding a table of contents
/// and a tall picture, then a paragraph after the code.
fn beside_a_sidebar(position: &str) -> Page {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/sidebar-gaps.html",
        "Sidebar gaps",
        800.0,
        700.0,
    );
    let body = p.body();
    let aside = p.element(
        body,
        "ASIDE",
        &[],
        &[("position", position)],
        Some(Rect::new(0.0, 40.0, 200.0, 420.0)),
    );
    for (k, name) in ["One", "Two", "Three", "Four"].iter().enumerate() {
        let y = 40.0 + 18.0 * k as f64;
        let href = format!("#{k}");
        let a = p.element(
            aside,
            "A",
            &[("href", href.as_str())],
            &[("display", "block")],
            Some(Rect::new(0.0, y, 80.0, 18.0)),
        );
        p.text(a, name, Rect::new(0.0, y, 40.0, 18.0));
    }
    p.image(
        aside,
        "ad.png",
        "An ad",
        Rect::new(0.0, 130.0, 200.0, 320.0),
    );
    let lead = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(220.0, 40.0, 560.0, 18.0)),
    );
    p.text(
        lead,
        "Before the code.",
        Rect::new(220.0, 40.0, 130.0, 18.0),
    );
    let pre = p.element(
        body,
        "PRE",
        &[],
        &[("white-space", "pre")],
        Some(Rect::new(220.0, 76.0, 560.0, 300.0)),
    );
    for (k, line) in ["let a = 1;", "let b = 2;", "a + b"].iter().enumerate() {
        let y = 76.0 + 100.0 * k as f64;
        p.text(pre, line, Rect::new(220.0, y, 90.0, 18.0));
    }
    let after = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(220.0, 420.0, 560.0, 18.0)),
    );
    p.text(
        after,
        "After the code.",
        Rect::new(220.0, 420.0, 120.0, 18.0),
    );
    build(&p.snapshot(), &mut Revisions::new())
}

#[test]
fn rows_blank_beside_a_sticky_sidebar_collapse() {
    let at = |lines: &[String], text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    let lines_of = |page: &Page| -> Vec<String> {
        projection(page, 100, (8.0, 18.0), &Marks::default())
            .iter()
            .map(Line::plain)
            .collect()
    };
    // A sticky sidebar stays in view as the page scrolls past it: the
    // rows blank in the main column beside its picture collapse.
    let sticky = beside_a_sidebar("sticky");
    assert!(sticky.layers.iter().any(|l| !l.fixed), "a sticky layer");
    let lines = lines_of(&sticky);
    assert!(
        at(&lines, "After the code") <= at(&lines, "a + b") + 2,
        "{lines:#?}"
    );
    assert!(lines.iter().any(|l| l.contains("One")), "{lines:#?}");
    // Beside a sidebar in the flow too: the main column's blocks pack
    // upwards, and the sidebar keeps its own rows.
    let lines = lines_of(&beside_a_sidebar("static"));
    assert!(
        at(&lines, "After the code") <= at(&lines, "a + b") + 2,
        "{lines:#?}"
    );
    assert_eq!(at(&lines, "Four"), at(&lines, "One") + 3, "{lines:#?}");
}

#[test]
fn a_sticky_sidebars_text_wraps_in_it_and_holds_no_gap_open_beside_it() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // A sticky sidebar 25 cells wide: a picture, then an ad's line whose
    // words need more cells than Chrome's glyphs took. Beside it, a
    // heading and, further down the page, code (#786: MDN read scrolled,
    // where the ad's text ran across the main column and the code went
    // under it, a screen down).
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/sidebar-gaps.html",
        "Sidebar gaps",
        800.0,
        900.0,
    );
    let body = p.body();
    let aside = p.element(
        body,
        "ASIDE",
        &[],
        &[("position", "sticky")],
        Some(Rect::new(0.0, 40.0, 200.0, 240.0)),
    );
    p.image(aside, "ad.png", "An ad", Rect::new(0.0, 40.0, 200.0, 180.0));
    let ad = p.element(
        aside,
        "P",
        &[],
        &[],
        Some(Rect::new(0.0, 230.0, 200.0, 18.0)),
    );
    p.text(
        ad,
        "Meet the open source control plane for your whole fleet.",
        Rect::new(0.0, 230.0, 196.0, 18.0),
    );
    let heading = p.element(
        body,
        "H2",
        &[],
        &[],
        Some(Rect::new(220.0, 40.0, 560.0, 18.0)),
    );
    p.text(heading, "Examples", Rect::new(220.0, 40.0, 80.0, 18.0));
    let pre = p.element(
        body,
        "PRE",
        &[],
        &[("white-space", "pre")],
        Some(Rect::new(220.0, 420.0, 560.0, 300.0)),
    );
    for (k, line) in ["let a = 1;", "let b = 2;", "a + b"].iter().enumerate() {
        let y = 420.0 + 100.0 * k as f64;
        p.text(pre, line, Rect::new(220.0, y, 90.0, 18.0));
    }
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    // The ad's words stay in the sidebar's columns.
    let width = lines
        .iter()
        .filter(|l| l.contains("Meet") || l.contains("fleet"))
        .map(|l| l.trim_end().chars().count())
        .max()
        .unwrap_or(0);
    assert!(width <= 26, "{lines:#?}");
    assert!(at("fleet") > at("Meet"), "{lines:#?}");
    // The code follows the heading, beside the sidebar, not under it.
    assert!(at("let a = 1;") <= at("Examples") + 2, "{lines:#?}");
}

/// The projection of a saved snapshot at `columns`: the page's lines, its
/// pinned strip's and its docked strip's.
fn strips(name: &str, columns: u16) -> (Vec<String>, Vec<String>, Vec<String>) {
    use noctiluca::__private::layout::project;
    let projection = project(&page(name), columns, (8.0, 18.0), &Marks::default());
    let plain = |lines: &[Line]| lines.iter().map(Line::plain).collect::<Vec<_>>();
    (
        plain(&projection.lines),
        projection
            .pinned
            .as_ref()
            .map_or(Vec::new(), |p| plain(&p.lines)),
        projection
            .docked
            .as_ref()
            .map_or(Vec::new(), |p| plain(&p.lines)),
    )
}

#[test]
fn a_sticky_header_read_while_scrolled_is_pinned_not_mid_page() {
    // search-results.html read with Chrome scrolled to its bottom (as a
    // short page was by the view's "near the end"): the sticky header is
    // reported where it is stuck, 327 pixels down, under the first result.
    let (lines, pinned, _) = strips("search-results-scrolled", 100);
    assert!(
        pinned.iter().any(|l| l.contains("Search [tide tables_]")),
        "{pinned:#?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains("tide tables_")),
        "{lines:#?}"
    );
    // The page starts with what is under the header: the result tabs.
    let first = lines.iter().position(|l| !l.trim().is_empty()).unwrap();
    assert!(lines[first].contains("All Images News"), "{lines:#?}");
}

#[test]
fn a_source_dialog_at_the_bottom_is_projected_separately_and_header_stays_pinned() {
    let page = page("product-grid-scrolled");
    let projection =
        noctiluca::__private::layout::project(&page, 100, (8.0, 18.0), &Marks::default());
    let lines = projection
        .lines
        .iter()
        .map(Line::plain)
        .collect::<Vec<_>>()
        .join("\n");
    let pinned = projection
        .pinned
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(Line::plain)
        .collect::<Vec<_>>()
        .join("\n");
    let popup = page
        .overlays
        .iter()
        .enumerate()
        .filter_map(|(index, _)| {
            noctiluca::__private::layout::project_overlay(
                &page,
                index,
                100,
                (8.0, 18.0),
                &Marks::default(),
            )
        })
        .map(|p| {
            p.lines
                .iter()
                .map(Line::plain)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .find(|text| text.contains("We use cookies"))
        .expect("source dialog was not projected separately");
    assert!(popup.contains("[Accept]"), "{popup}");
    assert!(!lines.contains("We use cookies"), "{lines}");
    assert!(pinned.contains("Search the shop"), "{pinned}");
    assert!(lines.contains("1-3 of over 2,000"), "{lines}");
}

#[test]
fn badges_over_a_picture_stay_in_its_cells() {
    use noctiluca::__private::layout::project;
    let page = page("overlays");
    let projection = project(&page, 100, (8.0, 18.0), &captions());
    let lines: Vec<String> = projection.lines.iter().map(Line::plain).collect();
    let region = |alt: &str| {
        let m = page
            .media
            .iter()
            .position(|m| m.alt.starts_with(alt))
            .unwrap();
        *projection.regions.iter().find(|r| r.media == m).unwrap()
    };
    let inside = |text: &str, r: noctiluca::__private::layout::Region| {
        (r.row..r.row + r.rows).any(|row| {
            // In cells, not bytes (the shading is three bytes a cell).
            lines[row].find(text).is_some_and(|at| {
                let at = lines[row][..at].chars().count();
                at >= r.column && at + text.len() <= r.column + r.cols
            })
        })
    };
    let past = region("Harbour at dusk");
    let live = region("Radar sweep");
    assert!(inside("1:02:33", past), "{lines:#?}");
    assert!(inside("LIVE", live), "{lines:#?}");
    assert!(inside("412 viewers", live), "{lines:#?}");
    // The duration at the picture's bottom right, LIVE at its top left.
    assert!(lines[past.row + past.rows - 1].contains("1:02:33"));
    assert!(lines[live.row].contains("LIVE"));
    // They take no rows of their own under it: its caption follows.
    assert!(lines[past.row + past.rows].contains("Image: Harbour at dusk"));
    assert_eq!(projection.overlays.len(), 3, "{:?}", projection.overlays);
}

#[test]
fn art_over_a_player_takes_none_of_its_rows() {
    use noctiluca::__private::layout::project;
    let page = page("overlays");
    let projection = project(&page, 100, (8.0, 18.0), &Marks::default());
    let art = page
        .media
        .iter()
        .position(|m| m.alt == "Channel offline art")
        .unwrap();
    let video = page
        .media
        .iter()
        .position(|m| m.kind == noctiluca::model::MediaKind::Video)
        .unwrap();
    assert!(projection.regions.iter().all(|r| r.media != art));
    let player = projection
        .regions
        .iter()
        .find(|r| r.media == video)
        .unwrap();
    // The thumbnails start under the player, not under the art too.
    let next = projection
        .regions
        .iter()
        .find(|r| r.row > player.row)
        .unwrap();
    assert!(
        next.row <= player.row + player.rows + 1,
        "{:?}",
        projection.regions
    );
}

#[test]
fn a_panel_under_an_opaque_layer_painted_above_it_is_not_drawn() {
    let (lines, _, docked) = strips("overlays", 100);
    let all = lines.join("\n");
    assert!(!all.contains("An error occurred"), "{all}");
    assert!(all.contains("This video is for viewers"), "{all}");
    assert!(all.contains("[Start watching]"), "{all}");
    assert!(docked.join(" ").contains("Join the Streams"), "{docked:#?}");
}

#[test]
fn icon_buttons_at_the_right_edge_shorten_rather_than_being_cut() {
    for columns in [100, 64, 50] {
        let (_, pinned, _) = strips("overlays", columns);
        let bar = &pinned[0];
        assert!(rich::cells::cell_len(bar) <= columns as usize, "{bar}");
        // Every face is whole or shortened with `…`, its bracket kept.
        for name in ["Prime", "Log", "Sign", "User"] {
            let at = bar
                .find(&format!("[{name}"))
                .unwrap_or_else(|| panic!("{bar}"));
            let face = &bar[at..at + bar[at..].find(']').unwrap_or_else(|| panic!("{bar}")) + 1];
            assert!(!face[1..].contains('['), "{name} in {bar}");
        }
    }
    let (_, pinned, _) = strips("overlays", 50);
    assert!(pinned[0].contains('…'), "{pinned:#?}");
}

#[test]
fn two_runs_that_touch_in_cells_keep_a_space_between_them() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // "16" views and "13y ago", 2 pixels apart in Chrome: snapped, the
    // first fills its cells up to where the second starts.
    let mut p = PageBuilder::new("https://fixture.example/meta.html", "Meta", 800.0, 100.0);
    let body = p.body();
    let views = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(100.0, 40.0, 16.0, 18.0)),
    );
    p.text(views, "16", Rect::new(100.0, 40.0, 16.0, 18.0));
    let age = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(118.0, 40.0, 50.0, 18.0)),
    );
    p.text(age, "13y ago", Rect::new(118.0, 40.0, 50.0, 18.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    assert!(lines.iter().any(|l| l.contains("16 13y ago")), "{lines:#?}");
}

#[test]
fn opaque_tall_fixed_dialog_does_not_mix_covered_underlay() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::layout::project;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new("https://example.test/layers", "Layers", 960.0, 720.0);
    p.view(0.0, 720.0);
    let body = p.body();
    let under = p.element(
        body,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(384.0, 272.0, 176.0, 40.0)),
    );
    p.paint(under, 10);
    p.text(
        under,
        "Underlying action",
        Rect::new(390.0, 278.0, 150.0, 18.0),
    );
    let panel = p.element(
        body,
        "DIV",
        &[],
        &[
            ("position", "fixed"),
            ("background-color", "rgb(55, 57, 82)"),
        ],
        Some(Rect::new(196.0, 72.0, 567.0, 532.0)),
    );
    p.paint(panel, 100);
    let dialog = p.element(
        panel,
        "DIV",
        &[("role", "dialog")],
        &[],
        Some(Rect::new(196.0, 72.0, 567.0, 532.0)),
    );
    let text = p.element(
        dialog,
        "P",
        &[],
        &[],
        Some(Rect::new(210.0, 272.0, 220.0, 18.0)),
    );
    p.paint(text, 101);
    p.text(text, "Dialog content", Rect::new(210.0, 272.0, 200.0, 18.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let projection = project(&page, 120, (8.0, 18.0), &Marks::default());
    let text = projection
        .lines
        .iter()
        .map(Line::plain)
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(page.overlays.len(), 1);
    assert!(!page.overlays[0].modal);
    assert!(
        text.contains("Underlying action"),
        "source underlay must remain in the page projection: {text}"
    );
    assert!(
        !text.contains("Dialog content"),
        "dialog remained in page flow: {text}"
    );
    let popup =
        noctiluca::__private::layout::project_overlay(&page, 0, 70, (8.0, 18.0), &Marks::default())
            .unwrap();
    let popup_text = popup
        .lines
        .iter()
        .map(Line::plain)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(popup_text.contains("Dialog content"), "{popup_text}");
    assert!(!popup_text.contains("Underlying action"), "{popup_text}");
}

fn source_dialog_layer(modal: bool, higher: bool) {
    use noctiluca::{
        __private::engine::{PageAction, Rect},
        __private::testing::{FakeEngine, PageBuilder},
        app::{Options, app},
        bookmarks::Bookmarks,
        config::{Config, Images, View},
    };
    use std::time::{Duration, Instant};
    let mut p = PageBuilder::new("https://example.test/popup.html", "Popup", 960.0, 720.0);
    p.view(0.0, 720.0);
    let body = p.body();
    let outside = p.element(
        body,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(0.0, 0.0, 160.0, 30.0)),
    );
    p.text(outside, "Outside", Rect::new(4.0, 4.0, 100.0, 18.0));
    let behind = p.element(
        body,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(384.0, 272.0, 176.0, 40.0)),
    );
    p.paint(behind, 10);
    p.text(
        behind,
        "Underlying action",
        Rect::new(390.0, 278.0, 150.0, 18.0),
    );
    let panel = p.element(
        body,
        "DIV",
        &[],
        &[
            ("position", "fixed"),
            ("background-color", "rgb(55, 57, 82)"),
        ],
        Some(Rect::new(196.0, 72.0, 567.0, 532.0)),
    );
    p.paint(panel, 100);
    let attrs = if modal {
        vec![("role", "dialog"), ("aria-modal", "true")]
    } else {
        vec![("role", "dialog")]
    };
    let dialog = p.element(
        panel,
        "DIV",
        &attrs,
        &[],
        Some(Rect::new(196.0, 72.0, 567.0, 532.0)),
    );
    let text = p.element(
        dialog,
        "P",
        &[],
        &[],
        Some(Rect::new(210.0, 100.0, 220.0, 18.0)),
    );
    p.text(text, "Dialog content", Rect::new(210.0, 100.0, 200.0, 18.0));
    let action = p.element(
        dialog,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(210.0, 140.0, 160.0, 30.0)),
    );
    p.text(action, "Choose", Rect::new(215.0, 145.0, 80.0, 18.0));
    let other = p.element(
        dialog,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(410.0, 140.0, 160.0, 30.0)),
    );
    p.text(other, "Second", Rect::new(415.0, 145.0, 80.0, 18.0));
    if !higher && !modal {
        for i in 0..45 {
            let y = 180.0 + f64::from(i) * 18.0;
            let row = p.element(
                dialog,
                "P",
                &[],
                &[],
                Some(Rect::new(210.0, y, 200.0, 18.0)),
            );
            p.text(
                row,
                &format!("Popup row {i}"),
                Rect::new(210.0, y, 180.0, 18.0),
            );
        }
        let deep = p.element(
            dialog,
            "BUTTON",
            &[],
            &[],
            Some(Rect::new(210.0, 1000.0, 150.0, 30.0)),
        );
        p.text(deep, "Deep action", Rect::new(210.0, 1000.0, 130.0, 18.0));
    }
    if higher {
        let over = p.element(
            body,
            "BUTTON",
            &[],
            &[],
            Some(Rect::new(700.0, 180.0, 55.0, 30.0)),
        );
        p.paint(over, 200);
        p.text(over, "Above", Rect::new(700.0, 180.0, 50.0, 18.0));
        let incoming = p.element(
            body,
            "BUTTON",
            &[],
            &[],
            Some(Rect::new(700.0, 900.0, 70.0, 30.0)),
        );
        p.paint(incoming, 201);
        p.text(incoming, "Incoming", Rect::new(700.0, 900.0, 65.0, 18.0));
        for i in 0..35 {
            let y = 740.0 + f64::from(i) * 30.0;
            let row = p.element(body, "P", &[], &[], Some(Rect::new(0.0, y, 140.0, 18.0)));
            p.text(
                row,
                &format!("Later row {i}"),
                Rect::new(0.0, y, 120.0, 18.0),
            );
        }
    }
    let model = build(&p.snapshot(), &mut Revisions::new());
    let higher_node = higher.then(|| model.find("button", "Above")[0].node);
    let incoming_node = higher.then(|| model.find("button", "Incoming")[0].node);
    let higher_hint = higher_node.map(|node| {
        let controls = model
            .controls
            .iter()
            .filter(|control| !control.disabled && !control.hover_only)
            .collect::<Vec<_>>();
        let index = controls
            .iter()
            .position(|control| control.node == node)
            .unwrap();
        noctiluca::__private::layout::hint_labels(controls.len())[index].clone()
    });
    let lower_node = model.find("button", "Underlying action")[0].node;
    assert!(
        !model.overlays[0].foreground.contains(&lower_node),
        "lower-painted control was promoted"
    );
    if let Some(node) = higher_node {
        assert!(
            model.overlays[0].foreground.contains(&node),
            "higher-painted control was not associated"
        );
    }
    let expected = model.find("button", "Second")[0].node;
    let choose = model.find("button", "Choose")[0].node;
    let deep = (!higher && !modal).then(|| model.find("button", "Deep action")[0].node);
    let hint_for = |node| {
        let controls = model
            .controls
            .iter()
            .filter(|c| !c.disabled && !c.hover_only)
            .collect::<Vec<_>>();
        let index = controls.iter().position(|c| c.node == node).unwrap();
        noctiluca::__private::layout::hint_labels(controls.len())[index].clone()
    };
    let choose_hint = hint_for(choose);
    let deep_hint = deep.map(hint_for);
    let outside_node = model.find("button", "Outside")[0].node;
    let visible = p.snapshot();
    p.set_style(panel, "opacity", "0");
    let hidden = p.snapshot();
    assert!(
        build(&hidden, &mut Revisions::new()).overlays.is_empty(),
        "hidden source still declared a dialog"
    );
    let engine = FakeEngine::from_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"),
    )
    .unwrap();
    let state = engine.state.clone();
    state
        .lock()
        .unwrap()
        .pages
        .insert("popup".into(), visible.clone());
    let mut driver = app(
        Box::new(engine),
        Options::default()
            .config(Config::default())
            .bookmarks(Bookmarks::default())
            .url("popup.html")
            .view(View::Projection)
            .images(Images::None),
    )
    .driver(120, 40);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        driver.settle();
        if driver.find_text("Choose").is_some() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "popup not shown: {}",
            driver.screen().plain().join("\n")
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(driver.find_text("Dialog content").is_some());
    assert!(driver.find_text("Underlying action").is_none());
    if let Some(deep_node) = deep {
        driver.press("f");
        driver.settle();
        assert!(
            driver.find_text(&format!("[{choose_hint}]")).is_some(),
            "popup hint was not visible"
        );
        driver.press("esc");
        use rich_intuituive::interact::{Event, Mouse, MouseKind};
        for _ in 0..35 {
            driver.event(Event::Mouse(Mouse::new(MouseKind::ScrollDown, 30, 10)));
        }
        driver.settle();
        assert!(
            driver.find_text("Deep action").is_some(),
            "popup did not scroll to its deep control: {:?}",
            driver.screen().plain()
        );
        driver.press("f");
        driver.settle();
        driver
            .find_text(&format!("[{}]", deep_hint.as_ref().unwrap()))
            .expect("scrolled popup hint was not visible");
        driver.type_text(deep_hint.as_ref().unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            driver.settle();
            if state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| matches!(a, PageAction::Click(node) if *node == deep_node))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "scrolled popup hint did not activate its source control"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        for _ in 0..35 {
            driver.event(Event::Mouse(Mouse::new(MouseKind::ScrollUp, 30, 10)));
        }
        driver.settle();
    }
    if modal {
        let focused = driver.focused_name();
        let before = state.lock().unwrap().actions.len();
        driver.press("f1");
        driver.settle();
        assert!(
            driver.find_text("Link hints").is_some(),
            "Actions did not open above source modal"
        );
        driver.press("esc");
        driver.settle();
        assert!(driver.find_text("Choose").is_some());
        assert_eq!(
            driver.focused_name(),
            focused,
            "source modal focus was not restored"
        );
        assert!(!state.lock().unwrap().actions[before..].iter().any(|a| matches!(a, PageAction::Key(key) if *key == rich_intuituive::interact::Key::parse("esc").unwrap())), "Actions Escape reached source");
        driver.press("a");
        driver.settle();
        assert!(
            driver.find_text("Choose").is_some(),
            "faithful projection lost source dialog"
        );
        driver.press("a");
        driver.press("r");
        driver.settle();
        let reader = driver.screen().plain().join("\n");
        assert!(
            reader.matches("Dialog content").count() <= 1,
            "Reader duplicated source popup: {reader}"
        );
        driver.press("r");
        driver.settle();
        assert!(
            driver.find_text("Choose").is_some(),
            "return to projection lost source dialog"
        );
    }
    if let Some(target) = higher_node {
        let (x, y) = driver
            .find_text("Above")
            .expect("higher-painted source control hidden by popup");
        let hint = higher_hint.as_ref().unwrap();
        driver.press("f");
        driver.settle();
        let (hint_x, hint_y) = driver
            .find_text(&format!("[{hint}]"))
            .expect("foreground hint is not visible");
        assert_eq!(hint_y, y);
        assert!(
            hint_x.abs_diff(x) <= 1,
            "hint appeared away from its source control"
        );
        driver.type_text(hint);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            driver.settle();
            if state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| matches!(a, PageAction::Click(node) if *node == target))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "foreground hint did not activate its source control"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let copies = driver
            .accessibility()
            .iter()
            .filter(|entry| entry.name.contains("Above"))
            .count();
        assert!(
            copies <= 1,
            "foreground duplicated accessibility entries: {copies}"
        );
        let previous = state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| matches!(a, PageAction::Click(node) if *node == target))
            .count();
        driver.click(x, y);
        let deadline = Instant::now() + Duration::from_secs(5);
        while state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| matches!(a, PageAction::Click(node) if *node == target))
            .count()
            <= previous
        {
            driver.settle();
            assert!(
                Instant::now() < deadline,
                "higher-painted source control did not receive click"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        driver.press("j j");
        driver.settle();
        let (moved_x, moved_y) = driver
            .find_text("Above")
            .expect("scrolled foreground disappeared");
        assert!(
            moved_y < y,
            "foreground did not follow underlay scroll: {y} -> {moved_y}"
        );
        assert_eq!(moved_x, x);
        let previous = state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| matches!(a, PageAction::Click(node) if *node == target))
            .count();
        driver.click(moved_x, moved_y);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            driver.settle();
            if state
                .lock()
                .unwrap()
                .actions
                .iter()
                .filter(|a| matches!(a, PageAction::Click(node) if *node == target))
                .count()
                > previous
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "scrolled foreground hit did not reach source"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        driver.press("home");
        driver.settle();
        assert!(driver.find_text("Incoming").is_none());
        for _ in 0..35 {
            driver.press("j");
        }
        driver.settle();
        let (incoming_x, incoming_y) = driver.find_text("Incoming").expect("higher-painted offscreen control was hidden after scrolling into popup without a source update");
        let incoming = incoming_node.unwrap();
        driver.click(incoming_x, incoming_y);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            driver.settle();
            if state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| matches!(a, PageAction::Click(node) if *node == incoming))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "incoming higher-painted control was not clickable"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        driver.press("home");
        driver.settle();
    }
    let (outside_x, outside_y) = driver.find_text("Outside").unwrap();
    driver.click(outside_x, outside_y);
    let until = Instant::now() + Duration::from_millis(250);
    while Instant::now() < until {
        driver.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    let outside_clicked = state
        .lock()
        .unwrap()
        .actions
        .iter()
        .any(|a| matches!(a, PageAction::Click(node) if *node == outside_node));
    assert_eq!(
        outside_clicked, !modal,
        "modal policy incorrectly routed outside click"
    );
    let target = format!("popup-control-{expected}");
    for _ in 0..12 {
        if driver.focused_name().as_deref() == Some(target.as_str()) {
            break;
        }
        driver.press("tab");
    }
    assert_eq!(
        driver.focused_name().as_deref(),
        Some(target.as_str()),
        "second control was not keyboard reachable"
    );
    driver.press("enter");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        driver.settle();
        if state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::Click(node) if *node == expected))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "keyboard action did not reach second source control"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let (x, y) = driver.find_text("Choose").unwrap();
    driver.click(x, y);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        driver.settle();
        if state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::Click(node) if *node == choose))
        {
            break;
        }
        assert!(Instant::now() < deadline, "popup action was not forwarded");
        std::thread::sleep(Duration::from_millis(10));
    }
    driver.press("esc");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        driver.settle();
        if state.lock().unwrap().actions.iter().any(|a| matches!(a, PageAction::Key(key) if *key == rich_intuituive::interact::Key::parse("esc").unwrap())) { break; }
        assert!(
            Instant::now() < deadline,
            "Escape was not forwarded to the source"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        driver.find_text("Choose").is_some(),
        "Escape hid a source-owned dialog without source change"
    );
    for (snapshot, should_show) in [(hidden, false), (visible.clone(), true)] {
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("popup".into(), snapshot);
            state
                .events
                .push(noctiluca::__private::engine::EngineEvent::Changed);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            driver.settle();
            if driver.find_text("Choose").is_some() == should_show {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "popup visibility did not update to {should_show}: {}",
                driver.screen().plain().join("\n")
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    if !modal {
        let engine = FakeEngine::from_dir(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"),
        )
        .unwrap();
        let state = engine.state.clone();
        state.lock().unwrap().pages.insert("popup".into(), visible);
        let policy = rich_intuituive::ImagePresentation::new(
            rich_art::picture::Pixels::Kitty,
            rich_intuituive::KittyFeatures::default()
                .unicode_placeholders(true)
                .native_animation(false),
            rich_intuituive::PixelFormats::cells().with(rich_art::picture::Pixels::Kitty),
        );
        let mut pixels = noctiluca::app::app_with_presentation(
            Box::new(engine),
            Options::default()
                .config(Config::default())
                .bookmarks(Bookmarks::default())
                .url("popup.html")
                .view(View::Pixels)
                .images(Images::Kitty),
            policy,
        )
        .driver(120, 40);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !state.lock().unwrap().screencast {
            pixels.settle();
            assert!(Instant::now() < deadline, "pixel view did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        pixels.settle();
        assert!(
            pixels.find_text("Dialog content").is_none(),
            "pixel view duplicated the projected dialog"
        );
        assert!(
            !pixels
                .accessibility()
                .iter()
                .any(|node| node.name.contains("Dialog content")),
            "pixel view exposed a duplicate projected dialog"
        );
    }
}

#[test]
fn source_nonmodal_dialog_is_shown_as_an_interactive_layer() {
    source_dialog_layer(false, false);
}

#[test]
fn oversized_nonmodal_popup_has_a_keyboard_scroll_route() {
    use noctiluca::{
        __private::engine::{PageAction, Rect},
        __private::testing::{FakeEngine, PageBuilder},
        app::{Options, app},
        bookmarks::Bookmarks,
        config::{Config, Images, View},
    };
    use std::time::{Duration, Instant};

    let mut p = PageBuilder::new(
        "https://example.test/keyboard.html",
        "Keyboard",
        960.0,
        4000.0,
    );
    p.view(0.0, 720.0);
    let body = p.body();
    let outside = p.element(
        body,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(0.0, 0.0, 140.0, 18.0)),
    );
    p.text(outside, "Outside", Rect::new(0.0, 0.0, 120.0, 18.0));
    for i in 0..80 {
        let y = 36.0 + f64::from(i) * 36.0;
        let row = p.element(body, "P", &[], &[], Some(Rect::new(0.0, y, 160.0, 18.0)));
        p.text(
            row,
            &format!("Underlay {i:02}"),
            Rect::new(0.0, y, 150.0, 18.0),
        );
    }
    let panel = p.element(
        body,
        "DIV",
        &[("role", "dialog"), ("aria-label", "Keyboard popup")],
        &[
            ("position", "fixed"),
            ("background-color", "rgb(55, 57, 82)"),
        ],
        Some(Rect::new(24.0, 72.0, 296.0, 288.0)),
    );
    p.paint(panel, 100);
    for i in 0..45 {
        let y = 90.0 + f64::from(i) * 18.0;
        let row = p.element(panel, "P", &[], &[], Some(Rect::new(32.0, y, 240.0, 18.0)));
        p.text(
            row,
            &format!("Popup paragraph {i:02}"),
            Rect::new(32.0, y, 230.0, 18.0),
        );
    }
    let action = p.element(
        panel,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(32.0, 1000.0, 150.0, 30.0)),
    );
    p.text(action, "Deep action", Rect::new(32.0, 1000.0, 130.0, 18.0));
    let model = build(&p.snapshot(), &mut Revisions::new());
    assert_eq!(model.overlays.len(), 1);
    assert!(!model.overlays[0].modal);
    let deep_node = model.find("button", "Deep action")[0].node;
    let outside_node = model.find("button", "Outside")[0].node;
    let controls = model
        .controls
        .iter()
        .filter(|c| !c.disabled && !c.hover_only)
        .collect::<Vec<_>>();
    let hints = noctiluca::__private::layout::hint_labels(controls.len());
    let hint_for = |node| hints[controls.iter().position(|c| c.node == node).unwrap()].clone();
    let deep_hint = hint_for(deep_node);
    let outside_hint = hint_for(outside_node);
    let engine = FakeEngine::from_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"),
    )
    .unwrap();
    let state = engine.state.clone();
    state
        .lock()
        .unwrap()
        .pages
        .insert("keyboard".into(), p.snapshot());
    let mut driver = app(
        Box::new(engine),
        Options::default()
            .config(Config::default())
            .bookmarks(Bookmarks::default())
            .url("keyboard.html")
            .view(View::Projection)
            .images(Images::None),
    )
    .driver(40, 24);
    let deadline = Instant::now() + Duration::from_secs(5);
    while driver.find_text("Popup paragraph 00").is_none() {
        driver.settle();
        assert!(
            Instant::now() < deadline,
            "popup not shown: {:?}",
            driver.screen().plain()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(driver.find_text("Deep action").is_none());
    driver.assert_focused("page");
    let page_focus = driver.focused();
    let status = driver.screen().plain()[22].clone();
    // The first ordinary Tab enters the popup's scroll pane, before any
    // of its controls have been materialized. Tab counts alone cannot
    // reveal those controls: PageDown must go to this focused pane.
    driver.press("tab");
    let popup_focus = driver.focused();
    assert!(popup_focus.is_some());
    assert_ne!(popup_focus, page_focus);
    for _ in 0..3 {
        driver.press("pagedown");
        assert_eq!(driver.focused(), popup_focus);
        assert_eq!(
            driver.screen().plain()[22],
            status,
            "popup scroll moved the underlay"
        );
        assert!(driver.find_text("Underlay 00").is_some());
    }
    assert!(driver.find_text("Popup paragraph 00").is_none());
    assert!(
        driver.find_text("Deep action").is_some(),
        "{:?}",
        driver.screen().plain()
    );
    driver.press("f");
    driver
        .find_text(&format!("[{deep_hint}]"))
        .expect("deep control hint must be visible before use");
    driver.type_text(&deep_hint);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        driver.settle();
        if state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::Click(node) if *node == deep_node))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "visible deep hint did not activate its control"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| matches!(a, PageAction::Click(node) if *node == deep_node))
            .count(),
        1
    );
    assert!(
        driver.find_text("Deep action").is_some(),
        "source popup was dismissed without a source update"
    );
    // Nonmodal focus can leave the popup. Its scroll stays put while the
    // page pane acts on a visible outside control and then scrolls itself.
    driver.press("shift+tab");
    driver.assert_focused("page");
    driver.press("f");
    driver
        .find_text(&format!("[{outside_hint}]"))
        .expect("outside control hint must be visible before use");
    driver.type_text(&outside_hint);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        driver.settle();
        if state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a, PageAction::Click(node) if *node == outside_node))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "nonmodal outside control was not usable"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| matches!(a, PageAction::Click(node) if *node == outside_node))
            .count(),
        1
    );
    let popup_rows = |d: &rich_intuituive::Driver| {
        d.screen().plain()[6..22]
            .iter()
            .map(|row| row.chars().skip(3).collect::<String>())
            .collect::<Vec<_>>()
    };
    let popup_before = popup_rows(&driver);
    let status_before = driver.screen().plain()[22].clone();
    driver.press("pagedown");
    driver.assert_focused("page");
    assert_ne!(
        driver.screen().plain()[22],
        status_before,
        "page pane did not scroll"
    );
    assert_eq!(
        popup_rows(&driver),
        popup_before,
        "underlay scrolling moved the popup"
    );
    assert!(driver.find_text("Deep action").is_some());
    let scrolled_status = driver.screen().plain()[22].clone();
    driver.press("tab pageup");
    assert_eq!(driver.focused(), popup_focus);
    assert_eq!(driver.screen().plain()[22], scrolled_status);
    assert_ne!(popup_rows(&driver), popup_before);
    for target in [deep_node, outside_node] {
        assert_eq!(
            state
                .lock()
                .unwrap()
                .actions
                .iter()
                .filter(|a| matches!(a, PageAction::Click(node) if *node == target))
                .count(),
            1,
            "source control was activated more than once"
        );
    }
}

#[test]
fn source_modal_dialog_blocks_outside_and_keeps_its_actions() {
    source_dialog_layer(true, false);
}

#[test]
fn opening_and_closing_a_fixed_dialog_keeps_the_underlay_scroll_anchor() {
    use noctiluca::{
        __private::engine::{EngineEvent, Rect},
        __private::testing::{FakeEngine, PageBuilder},
        app::{Options, app},
        bookmarks::Bookmarks,
        config::{Config, Images, View},
    };
    use std::time::{Duration, Instant};
    let mut p = PageBuilder::new("https://example.test/anchor.html", "Anchor", 960.0, 4000.0);
    p.view(0.0, 720.0);
    let body = p.body();
    for i in 0..80 {
        let y = i as f64 * 40.0;
        let block = p.element(body, "P", &[], &[], Some(Rect::new(0.0, y, 160.0, 18.0)));
        p.text(
            block,
            &format!("Anchor item {i:02}"),
            Rect::new(0.0, y, 150.0, 18.0),
        );
    }
    let panel = p.element(
        body,
        "DIV",
        &[("role", "dialog")],
        &[
            ("position", "fixed"),
            ("background-color", "rgb(55, 57, 82)"),
        ],
        Some(Rect::new(400.0, 72.0, 400.0, 532.0)),
    );
    p.paint(panel, 100);
    p.text(panel, "Popup visible", Rect::new(410.0, 100.0, 150.0, 18.0));
    let visible = p.snapshot();
    p.set_style(panel, "opacity", "0");
    let hidden = p.snapshot();
    let engine = FakeEngine::from_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"),
    )
    .unwrap();
    let state = engine.state.clone();
    state
        .lock()
        .unwrap()
        .pages
        .insert("anchor".into(), hidden.clone());
    let mut driver = app(
        Box::new(engine),
        Options::default()
            .config(Config::default())
            .bookmarks(Bookmarks::default())
            .url("anchor.html")
            .view(View::Projection)
            .images(Images::None),
    )
    .driver(120, 40);
    let deadline = Instant::now() + Duration::from_secs(5);
    while driver.find_text("Anchor item 00").is_none() {
        driver.settle();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..20 {
        driver.press("j");
    }
    driver.settle();
    let before = driver.screen().plain();
    let marker = before
        .iter()
        .find_map(|line| {
            line.split_whitespace()
                .collect::<Vec<_>>()
                .windows(3)
                .find(|w| w[0] == "Anchor" && w[1] == "item")
                .map(|w| w.join(" "))
        })
        .expect("scrolled anchor");
    assert_ne!(marker, "Anchor item 00");
    for (snapshot, popup) in [(visible, true), (hidden, false)] {
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("anchor".into(), snapshot);
            state.events.push(EngineEvent::Changed);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            driver.settle();
            if driver.find_text("Popup visible").is_some() == popup {
                break;
            }
            assert!(Instant::now() < deadline, "popup state did not change");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            driver.find_text(&marker).is_some(),
            "lost {marker} on popup={popup}: {:?}",
            driver.screen().plain()
        );
    }
}

#[test]
fn higher_painted_source_control_remains_above_a_nonmodal_popup() {
    source_dialog_layer(false, true);
}

#[test]
fn source_dialog_fits_narrow_off_right_and_short_viewports_with_reachable_controls() {
    use noctiluca::{
        __private::engine::{PageAction, Rect},
        __private::testing::{FakeEngine, PageBuilder},
        app::{Options, app},
        bookmarks::Bookmarks,
        config::{Config, Images, View},
    };
    use std::time::{Duration, Instant};
    for (columns, rows, source_x, source_y) in [
        (40, 24, 196.0, 72.0),
        (20, 16, 196.0, 72.0),
        (40, 24, 900.0, 500.0),
    ] {
        let mut p = PageBuilder::new("https://example.test/fit.html", "Fit", 960.0, 720.0);
        p.view(0.0, 720.0);
        let panel = p.element(
            p.body(),
            "DIV",
            &[("role", "dialog")],
            &[
                ("position", "fixed"),
                ("background-color", "rgb(55, 57, 82)"),
            ],
            Some(Rect::new(source_x, source_y, 567.0, 532.0)),
        );
        p.paint(panel, 100);
        let action = p.element(
            panel,
            "BUTTON",
            &[],
            &[],
            Some(Rect::new(source_x + 16.0, source_y + 18.0, 112.0, 30.0)),
        );
        p.text(
            action,
            "Accept",
            Rect::new(source_x + 16.0, source_y + 18.0, 90.0, 18.0),
        );
        let model = build(&p.snapshot(), &mut Revisions::new());
        let target = model.find("button", "Accept")[0].node;
        let engine = FakeEngine::from_dir(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots"),
        )
        .unwrap();
        let state = engine.state.clone();
        state
            .lock()
            .unwrap()
            .pages
            .insert("fit".into(), p.snapshot());
        let mut driver = app(
            Box::new(engine),
            Options::default()
                .config(Config::default())
                .bookmarks(Bookmarks::default())
                .url("fit.html")
                .view(View::Projection)
                .images(Images::None),
        )
        .driver(columns, rows);
        let deadline = Instant::now() + Duration::from_secs(2);
        let (x, y) = loop {
            driver.settle();
            if let Some(at) = driver.find_text("Accept") {
                break at;
            }
            assert!(
                Instant::now() < deadline,
                "popup control not identifiable in {columns}x{rows} at {source_x},{source_y}: {:?}",
                driver.screen().plain()
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        driver.click(x, y);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            driver.settle();
            if state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|action| matches!(action, PageAction::Click(node) if *node == target))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "fitted control was not reachable"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn a_skip_link_parked_above_a_top_bar_is_not_drawn() {
    // masthead.html: a fixed bar whose skip link sits at `top: -1000px`
    // until focused, read with the page scrolled 1500 px down (so the link
    // is inside the document, far above the viewport). Chrome draws it
    // nowhere; the bar's other controls stay.
    let page = page("masthead");
    let projected =
        noctiluca::__private::layout::project(&page, 120, (8.0, 18.0), &Marks::default());
    let bar: Vec<String> = projected
        .pinned
        .as_ref()
        .expect("the bar is pinned")
        .lines
        .iter()
        .map(Line::plain)
        .collect();
    let all = bar.join("\n");
    assert!(!all.contains("Skip navigation"), "{all}");
    for kept in [
        "[Guide]",
        "ClipTube",
        "Search",
        "[Voice]",
        "[Settings]",
        "[Sign in]",
    ] {
        assert!(all.contains(kept), "{kept} missing from\n{all}");
    }
}

#[test]
fn wrapping_action_labels_keep_their_row_and_source_order() {
    // WrapActionLabels (on by default) once left its buttons out of their
    // row: form.html's `[Send]` went to the next row, after
    // `[Unavailable]`, and media-grid's "Like this video" wrapped over
    // three rows in its narrow box.
    let rows = |name: &str| -> Vec<String> {
        noctiluca::__private::layout::project(&page(name), 100, (8.0, 18.0), &Marks::default())
            .lines
            .iter()
            .map(Line::plain)
            .collect()
    };
    let form = rows("form");
    let row = form
        .iter()
        .find(|r| r.contains("[Unavailable]"))
        .expect("the disabled button");
    let send = row
        .find("[Send]")
        .unwrap_or_else(|| panic!("[Send] left its row:\n{}", form.join("\n")));
    assert!(send < row.find("[Unavailable]").unwrap(), "{row}");
    let grid = rows("media-grid");
    assert!(
        grid.iter()
            .any(|r| r.contains("[Like this video]") && r.contains("[Share]")),
        "{}",
        grid.join("\n")
    );
}

#[test]
fn a_bars_centred_items_share_one_row_and_the_search_field_keeps_its_place() {
    // L2, masthead.html: the bar's menu button, logo text, search field
    // and buttons are each centred in its 56 px, as tall as they are, so
    // their tops round to rows 0 and 1. They are drawn on one row, and the
    // search field stays where Chrome put it (the sign-in run at the
    // right edge moves into its own free cells, not the whole row left).
    let page = page("masthead");
    let projected =
        noctiluca::__private::layout::project(&page, 120, (8.0, 18.0), &Marks::default());
    let bar: Vec<String> = projected
        .pinned
        .as_ref()
        .expect("the bar is pinned")
        .lines
        .iter()
        .map(Line::plain)
        .collect();
    assert_eq!(bar.len(), 1, "{bar:#?}");
    let row = &bar[0];
    for kept in [
        "[Guide]",
        "ClipTube",
        "Search [_]",
        "[Voice]",
        "[Settings]",
        "[Sign in]",
    ] {
        assert!(row.contains(kept), "{kept} missing from {row:?}");
    }
    // Chrome's search field starts at 352 px: column 44, give or take.
    let at = row.find("Search [_]").unwrap();
    assert!(
        (30..=46).contains(&at),
        "search field moved to {at}: {row:?}"
    );
    assert!(row.trim_end().ends_with("[Settings][Sign in]"), "{row:?}");
}

#[test]
fn a_results_metadata_stays_on_one_row_and_a_crowded_menu_keeps_its_face() {
    // result-rows.html. L6: `23M` and `11y ago`, two short pieces Chrome
    // puts on one line of a flex-wrap row, are not snapped to card columns
    // (one a row). L8: a menu button at the page's right edge, crowded by
    // the title beside it, keeps its whole face on the title's row; the
    // title wraps before it.
    let lines: Vec<String> = projection(&page("result-rows"), 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let text = lines.join("\n");
    // (With the dot the page's style sheet sets between them.)
    for pair in [
        "23M • 11y ago",
        "9M • 18y ago",
        "28K • 2d ago",
        "4K • 3w ago",
    ] {
        assert!(lines.iter().any(|l| l.contains(pair)), "{pair}: {text}");
    }
    let crowded = lines
        .iter()
        .find(|l| l.contains("A long title"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(crowded.trim_end().ends_with("[Action menu]"), "{text}");
    assert!(!lines.iter().any(|l| l.trim() == "[Action menu]"), "{text}");
    assert!(lines.iter().any(|l| l.contains("right edge")), "{text}");
}

#[test]
fn only_a_shelfs_paging_buttons_give_way_to_its_strip() {
    let page = page("product-grid");
    let cell = (8.0, 16.0);
    let named = |name: &str| {
        page.controls
            .iter()
            .find(|c| c.name == name)
            .unwrap()
            .clone()
    };
    // The shelf's own arrows, above and under it at its left end.
    assert!(noctiluca::__private::shelf::pages_a_shelf(
        &page.shelves,
        &named("Previous items"),
        cell
    ));
    assert!(noctiluca::__private::shelf::pages_a_shelf(
        &page.shelves,
        &named("Next items"),
        cell
    ));
    // A close button in the same place is not one.
    let mut close = named("Previous items");
    close.name = "Close".into();
    assert!(!noctiluca::__private::shelf::pages_a_shelf(
        &page.shelves,
        &close,
        cell
    ));
    // Nor a "Next" button at the far end from where it pages, above the shelf.
    let mut next = named("Previous items");
    next.name = "Next".into();
    assert!(!noctiluca::__private::shelf::pages_a_shelf(
        &page.shelves,
        &next,
        cell
    ));
}

/// reflow.html read 80 columns wide: lines of short boxes whose words need
/// more cells than Chrome's glyphs take (#880).
fn reflowed() -> Vec<String> {
    projection(&page("reflow"), 80, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect()
}

#[test]
fn a_short_text_wider_than_its_box_moves_what_follows_it_on_its_line() {
    let lines = reflowed();
    // A time in small type before its section's name: one line, not
    // `3 hrs` over `ago` (BBC News).
    assert!(
        lines
            .iter()
            .any(|l| l.contains("3 hrs ago Coast & Weather")),
        "{lines:#?}"
    );
    assert!(!lines.iter().any(|l| l.trim() == "ago"), "{lines:#?}");
    // A footer's links keep their words (Wikipedia's `Discla` / `imers`).
    for link in [
        "Privacy policy",
        "About the site",
        "Disclaimers",
        "Developers",
    ] {
        assert!(lines.iter().any(|l| l.contains(link)), "{link}: {lines:#?}");
    }
}

#[test]
fn a_line_too_long_for_its_row_moves_left_or_flows_onto_the_next_in_order() {
    let lines = reflowed();
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    // A header's icon buttons named in words and the trail between them
    // read in Chrome's order, onto a second row where the screen is too
    // narrow for the rest, never under the trail (MDN at 80 columns).
    let header = &lines[at("[Toggle sidebar]")];
    let order = ["[Toggle sidebar]", "Web", "HTML", "Reference", "Elements"];
    let places: Vec<usize> = order
        .iter()
        .map(|t| header.find(t).unwrap_or_else(|| panic!("{t}: {lines:#?}")))
        .collect();
    assert!(places.windows(2).all(|w| w[0] < w[1]), "{lines:#?}");
    assert!(
        at("[Switch color theme]") <= at("[Choose a language]"),
        "{lines:#?}"
    );
    assert!(
        at("[Choose a language]") <= at("[Toggle sidebar]") + 1,
        "{lines:#?}"
    );
    // A top bar's links flush with its right edge move left into the
    // cells free beside them, on one row (Wikipedia's `Create` /
    // `account`).
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Donate Create account Log in")),
        "{lines:#?}"
    );
}

#[test]
fn a_code_editors_lines_stay_lines() {
    // editor.html: a contenteditable box whose lines are blocks
    // (CodeMirror's), one empty, beside a gutter of line numbers, in a grid
    // whose header and editor each span its width.
    let page = page("editor");
    let editor = page
        .controls
        .iter()
        .find(|c| c.name == "Code")
        .expect("the editor");
    assert_eq!(
        editor.value.as_deref(),
        Some(
            "const items = [1, 4, 9];\n\nconst total = items.reduce((a, b) => a + b);\nconsole.log(total);"
        )
    );
    let lines: Vec<String> = projection(&page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:#?}"))
    };
    // One a row, as Chrome draws them, beside their numbers; not one face
    // cut to a row (`Code [const items = [1, 4, 9]; const total…]`).
    let first = at("const items = [1, 4, 9];");
    assert!(lines[first].trim_start().starts_with('1'), "{lines:#?}");
    assert_eq!(at("const total"), first + 2, "{lines:#?}");
    assert_eq!(at("console.log(total);"), first + 3, "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("Code [")), "{lines:#?}");
    // Under the example's header, in its column, not beside it; then the
    // buttons in order, then what follows the example.
    assert!(at("Try it") < first, "{lines:#?}");
    let column = |row: usize, text: &str| lines[row].find(text).unwrap();
    assert!(
        column(first, "const") < column(at("Try it"), "Try it") + 8,
        "{lines:#?}"
    );
    assert!(first < at("[ Run ]"), "{lines:#?}");
    assert!(at("[ Run ]") < at("[Reset]"), "{lines:#?}");
    assert!(at("[Reset]") < at("Syntax"), "{lines:#?}");
}

#[test]
fn a_code_samples_lines_are_consecutive_rows_each_number_on_its_line() {
    // The editor's lines are 22 pixels apart, a row is 18: placed by
    // their pixels, the numbers drifted off their lines (`3` beside the
    // fourth line) and left the third line without one.
    // As the app lays a page out: with the source's relationships.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/editor.json");
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let lines: Vec<String> =
        noctiluca::__private::layout::project_source(&source, 100, (8.0, 18.0), &Marks::default())
            .lines
            .iter()
            .map(Line::plain)
            .collect();
    let first = lines
        .iter()
        .position(|l| l.contains("const items = [1, 4, 9];"))
        .unwrap();
    let code = ["const items", "", "const total", "console.log(total);"];
    for (k, text) in code.iter().enumerate() {
        let line = lines[first + k].trim_start();
        let (number, rest) = line.split_once(' ').unwrap_or((line, ""));
        assert_eq!(number, (k + 1).to_string(), "line {}: {lines:#?}", k + 1);
        assert!(
            rest.trim_start().starts_with(text),
            "line {}: {lines:#?}",
            k + 1
        );
    }
    // No number is left on a row of its own under the code.
    assert!(
        !lines[first + code.len()..]
            .iter()
            .any(|l| matches!(l.trim(), "1" | "2" | "3" | "4")),
        "{lines:#?}"
    );
}

#[test]
fn a_code_editor_narrowed_by_its_grid_wraps_its_lines() {
    // editor.html, with a second item on the editor's grid row: the grid
    // snaps the two to card columns, narrower than the editor's longest
    // line, which wraps in its column rather than being cut at its edge.
    let mut page = page("editor");
    let mut beside = page.grids[0].items[1];
    beside.x = 600.0;
    beside.width = 16.0;
    page.grids[0].items.insert(2, beside);
    let lines: Vec<String> = projection(&page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let text: String = lines.iter().map(|l| l.trim()).collect();
    assert!(
        text.contains("const total = items.reduce((a, b) =") && text.contains("> a + b);"),
        "{lines:#?}"
    );
}

#[test]
fn a_paragraph_chrome_wrapped_in_its_column_keeps_wrapping_there() {
    // page.html's left section holds a paragraph Chrome wrapped into its
    // box; at 100 columns it wraps before the right column starts, and the
    // right column's text keeps its own column rather than following it.
    let (lines, _, _) = strips("page", 100);
    let row = lines
        .iter()
        .find(|l| l.contains("Coastal water"))
        .unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(
        !row.contains("world."),
        "not wrapped in its column: {lines:#?}"
    );
    let before = row.find("Before").expect("right column beside it");
    assert!(
        before > row.find("Coastal water").unwrap() + "Coastal water, all over the".len() + 1,
        "{lines:#?}"
    );
    assert!(
        lines.iter().any(|l| l.trim_start().starts_with("world.")),
        "{lines:#?}"
    );
}

/// infobox.html, an encyclopedia article: a table floated right beside
/// the lead and the first sections, a picture floated right and one left.
fn infobox(columns: u16, marks: &Marks) -> Vec<String> {
    projection(&page("infobox"), columns, (8.0, 18.0), marks)
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect()
}

#[test]
fn text_runs_beside_a_float_and_every_heading_keeps_its_body() {
    let floats = page("infobox").floats;
    assert_eq!(floats.len(), 3, "{floats:?}");
    assert!(floats[0].right && floats[1].right && !floats[2].right);
    // (The snapshot is Chrome's layout at 100 columns: at that width and
    // wider.)
    for columns in [100, 120] {
        let lines = infobox(columns, &Marks::default());
        let at = |text: &str| {
            lines
                .iter()
                .position(|l| l.contains(text))
                .unwrap_or_else(|| panic!("{text:?} at {columns}: {lines:#?}"))
        };
        // Each section's heading, then its first paragraph, a blank row
        // between them: no heading left with nothing under it, none of
        // the float's rows between a heading and its body.
        for (heading, body) in [
            ("Description [edit]", "The cell has no shell"),
            ("Taxonomy [edit]", "The species was described"),
            ("Distribution [edit]", "Blooms are reported"),
            ("Bioluminescence [edit]", "The glow is a chemical"),
        ] {
            let (h, b) = (at(heading), at(body));
            assert!(b > h && b <= h + 3, "{heading} at {columns}: {lines:#?}");
        }
        // The lead runs beside the infobox: its first line holds the
        // box's title too, and the box is to its right.
        // The box (its picture's rows) is to the lead's right, and the
        // box's title is at its top, no lower than the lead's first row.
        let first = at("is a free-living marine");
        let lead = &lines[first];
        assert!(
            lead.rfind('░').unwrap() > lead.find("is a free-living").unwrap(),
            "{lead}"
        );
        let title = lines
            .iter()
            .rposition(|l| l.trim_end().ends_with("Sea sparkle") && l.starts_with("  "))
            .unwrap();
        assert!(title + 2 >= first && title <= first, "{lines:#?}");
        // The box is one box: its rows follow one another, a label and its
        // value on one row, with no text of the article among them.
        let rows = [
            ("Domain:", "Eukaryota"),
            ("Clade:", "Alveolata"),
            ("Phylum:", "Dinoflagellata"),
            ("Class:", "Noctilucophyceae"),
            ("Order:", "Noctilucales"),
            ("Family:", "Noctilucaceae"),
            ("Genus:", "Noctiluca"),
        ];
        let first = at("Domain:");
        for (k, (label, value)) in rows.iter().enumerate() {
            let line = &lines[first + k];
            let (l, v) = (line.find(label), line.rfind(value));
            assert!(
                l.is_some() && v > l,
                "{label} {value} on row {k} at {columns}: {lines:#?}"
            );
        }
        // Under the box the text has the page's whole width again.
        let under = &lines[at("The species was described")];
        assert!(
            under.chars().count() > usize::from(columns) * 3 / 4,
            "{under}"
        );
        // No word is lost: the paragraph that ends beside the box and
        // goes on under it reads on in order.
        let all = lines.join(" ");
        let squeezed: String = all.split_whitespace().collect::<Vec<_>>().join(" ");
        for words in [
            "a breaking wave, a swimming fish",
            "a hand trailed in the water",
        ] {
            assert!(squeezed.contains(words), "{words:?} at {columns}");
        }
    }
}

#[test]
fn with_the_floats_rule_off_each_box_keeps_chromes_columns() {
    use noctiluca::__private::adapt::{Adapt, Rule};
    let marks = Marks {
        adapt: Adapt::default().with(Rule::Floats, false),
        ..Marks::default()
    };
    let lines = infobox(100, &marks);
    // Chrome put this paragraph under the box, at the page's width: it
    // keeps that width, wherever the box's rows end here.
    let line = lines
        .iter()
        .find(|l| l.contains("The species was described"))
        .unwrap();
    assert!(line.chars().count() > 75, "{line}");
    assert!(lines.iter().any(|l| l.contains("Domain:")));
}

#[test]
fn a_picture_in_a_table_is_drawn_as_a_picture() {
    // The infobox's photograph is a media region, not a cell's words.
    let page = page("infobox");
    let picture = page
        .media
        .iter()
        .position(|m| m.alt == "A bloom lighting the surf at night")
        .expect("the infobox's picture");
    use noctiluca::__private::layout::project;
    let projection = project(&page, 100, (8.0, 18.0), &Marks::default());
    let region = projection
        .regions
        .iter()
        .find(|r| r.media == picture)
        .expect("its region");
    assert!(region.rows >= 6 && region.cols >= 24, "{region:?}");
}

/// The style of the span that holds `text` in `page`'s projection.
fn style_of(page: &Page, text: &str) -> String {
    projection(page, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .flat_map(|line| &line.spans)
        .find(|span| span.text.contains(text))
        .unwrap_or_else(|| panic!("no span with {text:?}"))
        .style
        .clone()
}

#[test]
fn a_link_is_underlined_in_running_text_and_not_when_it_is_its_whole_block() {
    // In a sentence: the terminal's link colour, underlined.
    let inline = style_of(&page("reader"), "open sea");
    assert!(
        inline.contains("underline") && inline.contains("bright_blue"),
        "{inline}"
    );
    // A card's headline that is one link: bold, as the heading it is, with
    // no underline and no link colour (a front page of them read as one
    // blue, underlined block).
    let headline = style_of(&page("news"), "Storms expected");
    assert!(headline.contains("bold"), "{headline}");
    assert!(
        !headline.contains("underline") && !headline.contains("blue"),
        "{headline}"
    );
    // It is still the link: a click and a hint reach it.
    let news = page("news");
    let linked = projection(&news, 100, (8.0, 18.0), &Marks::default())
        .iter()
        .flat_map(|line| line.spans.clone())
        .find(|span| span.text.contains("Storms expected"))
        .unwrap();
    assert!(linked.control.is_some());
}

#[test]
fn a_block_in_a_bar_the_page_paints_stands_on_the_bars_colour() {
    // infobox.html has no coloured bar: nothing is grounded there.
    assert!(page("infobox").grounds.is_empty());
    // A page of ours with one: a saturated, short box under a block.
    let mut page = page("news");
    let node = page
        .blocks
        .iter()
        .find(|b| b.runs.iter().any(|r| r.text.contains("Fixture News")))
        .expect("the masthead")
        .node;
    page.grounds.insert(node, [255, 102, 0]);
    let style = style_of(&page, "Fixture News");
    assert!(style.ends_with("rgb(0,0,0) on rgb(255,102,0)"), "{style}");
    // With the page colours rule off, the page's own colours are used
    // as they are: no ground of ours.
    use noctiluca::__private::adapt::{Adapt, Rule};
    let marks = Marks {
        adapt: Adapt::default().with(Rule::PageColors, false),
        ..Marks::default()
    };
    let plain = projection(&page, 100, (8.0, 18.0), &marks)
        .iter()
        .flat_map(|line| line.spans.clone())
        .find(|span| span.text.contains("Fixture News"))
        .unwrap();
    assert!(!plain.style.contains("255,102,0"), "{}", plain.style);
}

/// front.html, a news front page: a lead of three parts of unequal width
/// (a text card with its headline at its top and its summary at its
/// bottom, a tall picture, a side column of two stories) over a row of
/// three cards.
fn front(columns: u16) -> Vec<String> {
    projection(&page("front"), columns, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect()
}

#[test]
fn a_front_page_keeps_its_columns_and_packs_its_blocks_upwards() {
    let lines = front(120);
    let row = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text:?}: {lines:#?}"))
    };
    let column = |text: &str| lines[row(text)].find(text).unwrap();
    // The lead's three parts stand side by side, as Chrome arranged them:
    // the headline, the picture and the side story start on one row, and
    // together they take the width (the side column starts past two
    // thirds of it).
    let top = row("Harbour lights up");
    assert!(lines[top].contains('░'), "{lines:#?}");
    assert!(lines[top].rfind('░').unwrap() > lines[top].len() * 2 / 3);
    assert!(row("Watch: why the sea glows") < top + 14, "{lines:#?}");
    assert!(column("Watch: why the sea glows") > 75, "{lines:#?}");
    // Blocks pack upwards. The card's summary follows its headline with
    // one blank row at most, though Chrome put it at the card's bottom,
    // 250 pixels down beside the picture.
    let headline_end = row("bloom returns");
    let summary = row("Thousands came");
    assert!(
        summary > headline_end && summary <= headline_end + 2,
        "{lines:#?}"
    );
    // The side column's second story follows its first, though Chrome
    // left three rows between them.
    let first_end = row("6 hrs ago");
    let second = row("Ferry timetable");
    assert!(second > first_end && second <= first_end + 2, "{lines:#?}");
    // In each part's own columns, no run of blank rows is longer than
    // one between its first and its last row of text.
    for (from, to) in [(0, 30), (88, 120)] {
        let cut = |l: &String| -> String {
            l.chars()
                .skip(from)
                .take(to - from)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let rows: Vec<String> = lines[top..row("26 mins ago").max(row("Just now")) + 1]
            .iter()
            .map(cut)
            .collect();
        let last = rows.iter().rposition(|r| !r.is_empty()).unwrap();
        let mut run = 0;
        for r in &rows[..=last] {
            run = if r.is_empty() { run + 1 } else { 0 };
            assert!(run <= 1, "a blank run in columns {from}..{to}: {rows:#?}");
        }
    }
    // Across the page, never more than two blank rows together.
    let mut run = 0;
    for l in &lines {
        run = if l.is_empty() { run + 1 } else { 0 };
        assert!(run <= 2, "{lines:#?}");
    }
    // The row of cards under the lead starts level, whatever the lead's
    // columns' lengths: the three pictures' first rows are one row.
    let cards = row("Fishing boats tied up") - 3;
    let level = lines[cards..]
        .iter()
        .position(|l| l.matches("░░░░░░░░░░ ").count() + usize::from(l.ends_with('░')) >= 3)
        .map(|at| cards + at);
    assert!(level.is_some_and(|at| at <= cards + 1), "{lines:#?}");
    // And the three headlines under them are on one row.
    assert_eq!(row("Boats stay in"), row("Council asks visitors"));
    assert_eq!(row("Boats stay in"), row("Lighthouse opens"));
}

#[test]
fn a_small_pictures_name_reads_in_its_box_or_the_picture_stays() {
    use noctiluca::__private::layout::name_reads;
    // A masthead's logo, two rows of cells: its name, where pictures are
    // cells. All of it fits, or the box is wide enough for most of it.
    assert!(name_reads("Fixture Daily", 17, 2));
    assert!(name_reads("Fixture Broadcasting Corporation", 17, 2));
    assert!(name_reads("Home", 5, 1));
    // An icon's name that would be cut to a letter: the picture.
    assert!(!name_reads("A glowing wave", 5, 1));
    // No name, or a picture of three rows or more: the picture.
    assert!(!name_reads("", 17, 2));
    assert!(!name_reads("Fixture Daily", 17, 3));
}

#[test]
fn rows_saved_under_a_capped_picture_never_reorder_a_column() {
    // sidebar-gaps.html, as Chrome lays it out: a sticky sidebar whose
    // tall picture is capped, beside a column of a paragraph, code, a
    // paragraph, code and a paragraph. The rows the picture saves move
    // what is under its old bottom up, and "After the code." is beside
    // it, above that bottom: the code after it stops under it, and the
    // column reads in the page's order.
    let lines: Vec<String> = projection(&page("sidebar-gaps"), 100, (8.0, 18.0), &Marks::default())
        .iter()
        .map(Line::plain)
        .collect();
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    let order = [
        "Before the code",
        "let total",
        "println!",
        "After the code",
        "let words",
        "max_by_key",
        "The last paragraph",
    ];
    for pair in order.windows(2) {
        assert!(at(pair[0]) < at(pair[1]), "{pair:?}: {lines:#?}");
    }
    // And packed: each follows the one before it two rows on at most.
    assert!(at("After the code") <= at("println!") + 2, "{lines:#?}");
    assert!(at("let words") <= at("After the code") + 2, "{lines:#?}");
    assert!(
        at("The last paragraph") <= at("max_by_key") + 2,
        "{lines:#?}"
    );
}

#[test]
fn a_long_label_is_cut_to_a_few_rows() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/labels.html",
        "Labels",
        320.0,
        600.0,
    );
    let body = p.body();
    let first = p.element(body, "P", &[], &[], Some(Rect::new(0.0, 0.0, 320.0, 18.0)));
    p.text(first, "Above the button.", Rect::new(0.0, 0.0, 140.0, 18.0));
    // A button Chrome draws on one clipped line, its label thirty words.
    let button = p.element(
        body,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(0.0, 36.0, 320.0, 18.0)),
    );
    let label = (1..=30)
        .map(|n| format!("chapter{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    p.text(button, &label, Rect::new(0.0, 36.0, 320.0, 18.0));
    let last = p.element(body, "P", &[], &[], Some(Rect::new(0.0, 72.0, 320.0, 18.0)));
    p.text(last, "After the button.", Rect::new(0.0, 72.0, 140.0, 18.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 40, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    // The label: its first words, four rows (one of Chrome's and three
    // more), ended with an ellipsis; the page goes on under it. In full
    // it would take eight.
    let start = at("[chapter1 ");
    let end = at("After the button");
    assert!(end - start <= 5, "{lines:#?}");
    let rows: Vec<&String> = lines[start..end].iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(rows.len(), 4, "{lines:#?}");
    assert!(rows[3].ends_with("…]"), "{lines:#?}");
    assert!(rows.iter().all(|l| l.chars().count() <= 40), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("chapter30")), "{lines:#?}");
}

#[test]
fn a_box_with_nothing_to_show_takes_no_row() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // A short label right above a title is folded in front of the title's
    // text, which empties the label's own box. The emptied box takes no
    // row: the title starts where the label was, one blank row under the
    // paragraph above (Chrome's gap), level with the text beside it. The
    // empty box used to hold that row, and push both a row down.
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/empty.html",
        "Empty",
        480.0,
        600.0,
    );
    let body = p.body();
    let first = p.element(body, "P", &[], &[], Some(Rect::new(0.0, 0.0, 480.0, 18.0)));
    p.text(first, "Above the cards.", Rect::new(0.0, 0.0, 140.0, 18.0));
    let label = p.element(body, "P", &[], &[], Some(Rect::new(0.0, 36.0, 200.0, 18.0)));
    p.text(label, "Sponsored", Rect::new(0.0, 36.0, 72.0, 18.0));
    let title = p.element(
        body,
        "H3",
        &[],
        &[],
        Some(Rect::new(0.0, 54.0, 200.0, 18.0)),
    );
    p.text(title, "Tidewell kettle", Rect::new(0.0, 54.0, 120.0, 18.0));
    let beside = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(240.0, 36.0, 240.0, 36.0)),
    );
    p.text(
        beside,
        "Beside the card, two lines of text here.",
        Rect::new(240.0, 36.0, 240.0, 36.0),
    );
    let last = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(0.0, 108.0, 480.0, 18.0)),
    );
    p.text(last, "After the cards.", Rect::new(0.0, 108.0, 140.0, 18.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 60, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    let title = at("Sponsored · Tidewell kettle");
    assert_eq!(title - at("Above the cards"), 2, "{lines:#?}");
    assert_eq!(at("Beside the card"), title, "{lines:#?}");
}

#[test]
fn a_nameless_icon_beside_its_own_words_takes_no_cells() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // A side menu's entries: each a link with a drawing (no name, an
    // icon's size) above its word. The drawing says nothing the word does
    // not, so it takes no cells and the words follow each other. A link
    // that is only a drawing keeps it: there it is all there is.
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/icons.html",
        "Icons",
        320.0,
        600.0,
    );
    let body = p.body();
    for (row, word) in ["Home", "Shorts", "Library"].iter().enumerate() {
        let y = 72.0 * row as f64;
        let link = p.element(
            body,
            "A",
            &[("href", "/somewhere")],
            &[],
            Some(Rect::new(0.0, y, 72.0, 72.0)),
        );
        p.element(
            link,
            "svg",
            &[],
            &[],
            Some(Rect::new(24.0, y + 8.0, 24.0, 24.0)),
        );
        p.text(link, word, Rect::new(16.0, y + 40.0, 40.0, 18.0));
    }
    let alone = p.element(
        body,
        "A",
        &[("href", "/elsewhere")],
        &[],
        Some(Rect::new(160.0, 0.0, 24.0, 24.0)),
    );
    p.element(
        alone,
        "svg",
        &[],
        &[],
        Some(Rect::new(160.0, 0.0, 24.0, 24.0)),
    );
    let page = build(&p.snapshot(), &mut Revisions::new());
    assert_eq!(page.word_icons, vec![0, 1, 2], "{:#?}", page.media);
    let lines: Vec<String> = projection(&page, 40, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    // No placeholder in the menu's columns; the words are all there.
    for word in ["Home", "Shorts", "Library"] {
        assert!(lines.iter().any(|l| l.contains(word)), "{lines:#?}");
    }
    assert!(
        lines.iter().all(|l| !l.chars().take(9).any(|c| c == '░')),
        "{lines:#?}"
    );
}

#[test]
fn a_long_label_after_a_short_text_does_not_move_its_row_to_the_left_edge() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // In the right half of the page: a paragraph, and under it a short
    // text in a box a little narrower than its cells, followed on its
    // line by a button whose label is a long list Chrome clips to its
    // box. The left half is empty at those rows. The short text stays in
    // its column, under the paragraph: the label goes under it, cut. The
    // run used to move left by the label's whole length, to the page's
    // edge, where packing lifted it above the paragraph.
    let mut p = PageBuilder::new("file:///noctiluca/fixtures/run.html", "Run", 960.0, 600.0);
    let body = p.body();
    let above = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(520.0, 0.0, 440.0, 18.0)),
    );
    p.text(
        above,
        "The paragraph above.",
        Rect::new(520.0, 0.0, 160.0, 18.0),
    );
    let count = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(600.0, 36.0, 56.0, 18.0)),
    );
    p.text(count, "9 chapters", Rect::new(600.0, 36.0, 56.0, 18.0));
    let button = p.element(
        body,
        "BUTTON",
        &[],
        &[],
        Some(Rect::new(660.0, 36.0, 232.0, 18.0)),
    );
    let label = (1..=9)
        .map(|n| format!("Feature {n}"))
        .collect::<Vec<_>>()
        .join(" | ");
    p.text(button, &label, Rect::new(660.0, 36.0, 232.0, 18.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let find = |t: &str| {
        lines
            .iter()
            .enumerate()
            .find_map(|(row, l)| l.find(t).map(|at| (row, l[..at].chars().count())))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    let (above_row, _) = find("The paragraph above.");
    let (row, column) = find("9 chapters");
    assert!(column >= 70, "{lines:#?}");
    assert!(row > above_row, "{lines:#?}");
    let (label_row, label_column) = find("[Feature 1 ");
    assert!(label_column >= 70 && label_row >= row, "{lines:#?}");
    assert!(lines.iter().all(|l| l.chars().count() <= 120), "{lines:#?}");
}

/// A page 480 pixels wide (60 cells) whose side column Chrome laid out
/// at `side_x`, with `in_scroller` putting that column inside a box that
/// scrolls sideways.
fn with_a_side_column(side_x: f64, in_scroller: bool) -> Vec<String> {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/side-column.html",
        "Side column",
        480.0,
        600.0,
    );
    let body = p.body();
    let main = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(0.0, 0.0, 480.0, 90.0)),
    );
    for (n, text) in ["The player is here.", "Under it, the channel's name."]
        .iter()
        .enumerate()
    {
        let y = 36.0 * n as f64;
        let para = p.element(main, "P", &[], &[], Some(Rect::new(0.0, y, 480.0, 18.0)));
        p.text(para, text, Rect::new(0.0, y, 240.0, 18.0));
    }
    let holder = if in_scroller {
        let strip = p.element(
            body,
            "DIV",
            &[],
            &[],
            Some(Rect::new(0.0, 0.0, 480.0, 90.0)),
        );
        p.set_style(strip, "overflow-x", "auto");
        strip
    } else {
        body
    };
    let side = p.element(
        holder,
        "DIV",
        &[],
        &[],
        Some(Rect::new(side_x, 0.0, 240.0, 90.0)),
    );
    let head = p.element(
        side,
        "H4",
        &[],
        &[],
        Some(Rect::new(side_x + 16.0, 0.0, 200.0, 18.0)),
    );
    p.text(
        head,
        "Stream chat",
        Rect::new(side_x + 16.0, 0.0, 90.0, 18.0),
    );
    let said = p.element(
        side,
        "P",
        &[],
        &[],
        Some(Rect::new(side_x + 16.0, 36.0, 200.0, 36.0)),
    );
    p.text(
        said,
        "Welcome to the chat room, everyone here says hello.",
        Rect::new(side_x + 16.0, 36.0, 200.0, 36.0),
    );
    let page = build(&p.snapshot(), &mut Revisions::new());
    projection(&page, 60, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect()
}

#[test]
fn a_side_column_right_of_the_window_drops_under_the_main_one() {
    // A page that keeps its own least width puts its side column (a chat
    // beside a player) where the window ends. It is stacked under what
    // fits, at the left, as wide as Chrome made it: its words whole, in
    // order. It used to be squeezed into the last column, a letter a row.
    let lines = with_a_side_column(480.0, false);
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    let (main, head, said) = (
        at("Under it, the channel's name."),
        at("Stream chat"),
        at("Welcome to the chat room,"),
    );
    assert!(main < head && head < said, "{lines:#?}");
    assert!(lines[head].starts_with("  Stream chat"), "{lines:#?}");
    assert!(
        lines[said..].iter().any(|l| l.contains("says hello.")),
        "{lines:#?}"
    );
    // Nothing of it is left in the window's last columns.
    assert!(
        lines[..=main].iter().all(|l| l.chars().count() < 40),
        "{lines:#?}"
    );
    // A column that fits stays beside the main one.
    let beside = with_a_side_column(240.0, false);
    let row = |t: &str| beside.iter().position(|l| l.contains(t));
    assert_eq!(
        row("Stream chat"),
        row("The player is here."),
        "{beside:#?}"
    );
    // What a sideways scroller holds past the window is its own to page:
    // it is not moved under the page.
    let held = with_a_side_column(480.0, true);
    assert!(
        !held.iter().any(|l| l.starts_with("  Stream chat")),
        "{held:#?}"
    );
}

#[test]
fn a_cells_paragraphs_stay_paragraphs_and_its_header_keeps_its_line() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // A thread laid out as a table: each comment is a row whose cell
    // holds a header line (author, age), the comment's paragraphs eight
    // pixels apart, and a link under them. The header keeps its own
    // line; paragraphs have an empty line between them, though eight
    // pixels are under half a row; and the next comment keeps the blank
    // row over it when the one above takes more rows than Chrome's
    // pixels. The cell's text used to run on as one block.
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/thread.html",
        "Thread",
        640.0,
        600.0,
    );
    let body = p.body();
    let table = p.element(
        body,
        "TABLE",
        &[],
        &[("display", "table")],
        Some(Rect::new(0.0, 0.0, 640.0, 160.0)),
    );
    let mut y = 0.0;
    for (who, paragraphs) in [
        (
            "ada 2 hours ago",
            vec!["First point made.", "Second point made."],
        ),
        ("bob 1 hour ago", vec!["A short answer."]),
    ] {
        let height = 12.0 + 5.0 + 22.0 * paragraphs.len() as f64 + 11.0;
        let row = p.element(
            table,
            "TR",
            &[],
            &[("display", "table-row")],
            Some(Rect::new(0.0, y, 640.0, height)),
        );
        let cell = p.element(
            row,
            "TD",
            &[],
            &[("display", "table-cell")],
            Some(Rect::new(0.0, y, 640.0, height)),
        );
        let head = p.element(cell, "DIV", &[], &[], Some(Rect::new(0.0, y, 640.0, 12.0)));
        p.text(head, who, Rect::new(0.0, y, 120.0, 12.0));
        let mut at = y + 17.0;
        for text in paragraphs {
            let para = p.element(cell, "P", &[], &[], Some(Rect::new(0.0, at, 640.0, 14.0)));
            p.text(para, text, Rect::new(0.0, at, 160.0, 14.0));
            at += 22.0;
        }
        let link = p.element(cell, "P", &[], &[], Some(Rect::new(0.0, at, 640.0, 11.0)));
        let a = p.element(
            link,
            "A",
            &[("href", "/reply")],
            &[("display", "inline")],
            Some(Rect::new(0.0, at, 30.0, 11.0)),
        );
        p.text(a, "reply", Rect::new(0.0, at, 30.0, 11.0));
        y += height + 12.0;
    }
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 80, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {lines:#?}"))
    };
    assert_eq!(
        lines[at("ada 2 hours ago")],
        "ada 2 hours ago",
        "{lines:#?}"
    );
    assert_eq!(at("First point"), at("ada 2 hours ago") + 1, "{lines:#?}");
    assert_eq!(at("Second point"), at("First point") + 2, "{lines:#?}");
    assert_eq!(lines[at("First point") + 1], "", "{lines:#?}");
    // The next comment: a blank row over it, its header on its own line.
    let bob = at("bob 1 hour ago");
    assert_eq!(lines[bob - 1], "", "{lines:#?}");
    assert!(lines[bob - 2].contains("reply"), "{lines:#?}");
    assert_eq!(at("A short answer."), bob + 1, "{lines:#?}");
}

/// A card as a results page lays it out: a title, a 40 px menu button at
/// its right whose box starts above the title's first line, and a strip
/// under them of a number, a label, a chapter's button and a `More`
/// button, the chapter's label `chapter_text` in a box of 24 cells.
fn crowded_card(title_text: &str, title: (f64, f64), chapter_text: &str) -> Vec<String> {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/crowded-card.html",
        "Crowded",
        960.0,
        900.0,
    );
    let body = p.body();
    let above = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(524.0, 482.0, 364.0, 36.0)),
    );
    p.text(
        above,
        "The card above ends here, with two lines of its own text.",
        Rect::new(524.0, 482.0, 364.0, 36.0),
    );
    let (title_width, title_height) = title;
    let heading = p.element(
        body,
        "H3",
        &[],
        &[],
        Some(Rect::new(524.0, 606.0, title_width, title_height + 6.0)),
    );
    p.text(
        heading,
        title_text,
        Rect::new(524.0, 608.0, title_width, title_height),
    );
    p.element(
        body,
        "BUTTON",
        &[("aria-label", "Action menu")],
        &[],
        Some(Rect::new(896.0, 595.0, 40.0, 40.0)),
    );
    let number = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(532.0, 700.0, 52.0, 18.0)),
    );
    p.text(number, "No. 1", Rect::new(532.0, 702.0, 40.0, 14.0));
    let label = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(596.0, 700.0, 94.0, 18.0)),
    );
    p.text(
        label,
        "Matching chapter",
        Rect::new(596.0, 702.0, 94.0, 14.0),
    );
    let chapter = p.element(
        body,
        "BUTTON",
        &[],
        &[("overflow-y", "hidden")],
        Some(Rect::new(696.0, 700.0, 196.0, 18.0)),
    );
    p.text(chapter, chapter_text, Rect::new(696.0, 702.0, 192.0, 32.0));
    p.element(
        body,
        "BUTTON",
        &[("aria-label", "More")],
        &[],
        Some(Rect::new(892.0, 689.0, 40.0, 40.0)),
    );
    let page = build(&p.snapshot(), &mut Revisions::new());
    projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect()
}

#[test]
fn a_controls_label_is_never_split_over_rows() {
    // The menu button's box is taller than its face and starts above the
    // title's line: its face is on the row of its box's middle, the
    // title's row, whole, and the title wraps before it. It used to go a
    // row above the title, into the card above, as `[Action` / `menu]`.
    let long = "Learn the whole language in one sitting, a complete course";
    let chapter = "0:57 Part I: Why the code does not break";
    let lines = crowded_card(long, (364.0, 46.0), chapter);
    let text = lines.join("\n");
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {text}"))
    };
    assert!(
        lines[at("Learn the whole")].ends_with("[Action menu]"),
        "{text}"
    );
    assert!(!text.contains("[Action\n"), "{text}");
    // A label wider in cells than its box, between a label and a button:
    // one row, cut with `…` inside its brackets (the page clips it too);
    // never `break]` on a row of its own, nor `[More]`.
    let strip = &lines[at("Matching chapter")];
    assert!(strip.contains("Matching chapter [0:57 Part I"), "{text}");
    assert!(strip.ends_with("…] [More]"), "{text}");
    assert!(!text.contains("break]"), "{text}");
    // A short title far from the button: still one row, the button's.
    let lines = crowded_card("A short title", (110.0, 20.0), chapter);
    let text = lines.join("\n");
    let row = lines
        .iter()
        .find(|l| l.contains("A short title"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(row.ends_with("[Action menu]"), "{text}");
    // With room on the row, the label is whole.
    let lines = crowded_card(long, (364.0, 46.0), "0:57 Part I: Why");
    let text = lines.join("\n");
    let strip = lines
        .iter()
        .find(|l| l.contains("Matching chapter"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        strip.contains("Matching chapter [ 0:57 Part I: Why ]"),
        "{text}"
    );
    assert!(strip.ends_with("[More]"), "{text}");
}

#[test]
fn a_run_of_icon_buttons_named_in_words_goes_on_whole_over_the_next_row() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // Six 24 px icon buttons, 40 px apart, each named in words: 135 cells
    // of faces for a row of 120. Each face is whole, the run going on
    // over the next row from its first column; none is split over rows
    // (`[Follow us on` / `harbourgram]`) or cut so that all read alike.
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/follow.html",
        "Follow",
        960.0,
        200.0,
    );
    let body = p.body();
    let label = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(16.0, 40.0, 114.0, 19.0)),
    );
    p.text(label, "Follow us on:", Rect::new(16.0, 40.0, 104.0, 19.0));
    let names = [
        "x",
        "tidebook",
        "harbourgram",
        "wavetok",
        "pierlinked",
        "glowtube",
    ];
    for (k, name) in names.iter().enumerate() {
        let label = format!("Follow us on {name}");
        p.element(
            body,
            "BUTTON",
            &[("aria-label", label.as_str())],
            &[],
            Some(Rect::new(170.0 + 40.0 * k as f64, 38.0, 24.0, 24.0)),
        );
    }
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let text = lines.join("\n");
    for name in names {
        assert!(text.contains(&format!("[Follow us on {name}]")), "{text}");
    }
    let rows: Vec<&String> = lines.iter().filter(|l| l.contains("[Follow")).collect();
    assert_eq!(rows.len(), 2, "{text}");
    assert!(rows[0].starts_with("  Follow us on:"), "{text}");
    assert!(!text.contains('…'), "{text}");
}

/// A card's strip as a results page lays it out: a line of figures, then
/// a channel's avatar, `side` pixels square at `top`, in a link a little
/// larger than it, with its name beside it, the name's line centred on
/// the avatar (a few pixels lower than its top), then a line of text
/// under them.
fn avatar_row(top: f64, side: f64) -> Vec<String> {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/avatar-row.html",
        "Avatar",
        960.0,
        900.0,
    );
    let body = p.body();
    let figures = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(524.0, top - 30.0, 200.0, 18.0)),
    );
    p.text(
        figures,
        "2.7M views 5y ago",
        Rect::new(524.0, top - 30.0, 140.0, 18.0),
    );
    let link = p.element(
        body,
        "A",
        &[
            ("href", "/channel"),
            ("aria-label", "Go to channel Harbour Lights"),
        ],
        &[],
        Some(Rect::new(524.0, top, side + 8.0, side + 2.0)),
    );
    p.image(link, "avatar.png", "", Rect::new(524.0, top, side, side));
    let middle = top + side / 2.0 - 6.0;
    let name = p.element(
        body,
        "DIV",
        &[],
        &[],
        Some(Rect::new(524.0 + side + 8.0, middle - 2.0, 59.0, 18.0)),
    );
    p.text(
        name,
        "Harbour Lights",
        Rect::new(524.0 + side + 8.0, middle, 96.0, 14.0),
    );
    let after = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(524.0, top + side + 12.0, 364.0, 18.0)),
    );
    p.text(
        after,
        "A description of the video under the channel's name.",
        Rect::new(524.0, top + side + 12.0, 364.0, 18.0),
    );
    let page = build(&p.snapshot(), &mut Revisions::new());
    projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect()
}

#[test]
fn a_small_picture_sits_on_the_row_of_the_text_beside_it() {
    // The avatar's top rounds to the row above its name's (168 px is row
    // 9.3, the name's 174 px row 9.7): it used to take that row on its
    // own, the name on the row under it. However tall (up to three
    // rows), the name is on one of its rows, never under it.
    for (top, side) in [(168.0, 24.0), (612.0, 24.0), (162.0, 36.0), (156.0, 48.0)] {
        let lines = avatar_row(top, side);
        let text = lines.join("\n");
        let at = |t: &str| {
            lines
                .iter()
                .position(|l| l.contains(t))
                .unwrap_or_else(|| panic!("{t}: {text}"))
        };
        let pictures: Vec<usize> = (0..lines.len())
            .filter(|&r| lines[r].contains('░'))
            .collect();
        let name = at("Harbour Lights");
        assert!(!pictures.is_empty(), "{side}: {text}");
        assert!(pictures.contains(&name), "{side}: {text}");
        assert!(at("2.7M views") < pictures[0], "{side}: {text}");
        assert!(
            at("A description") > *pictures.last().unwrap(),
            "{side}: {text}"
        );
    }
}

/// A heading holding a drawing named by its `<title>` (`icon_name`,
/// `width` by `height` pixels) and then `words` of its own, if any. The
/// drawing's still came back one flat colour (a glyph drawn in one
/// colour), as the tab finds it.
fn titled_icon_heading(icon_name: &str, size: (f64, f64), words: Option<&str>) -> String {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/quote-card.html",
        "Quote",
        960.0,
        400.0,
    );
    let body = p.body();
    let heading = p.element(
        body,
        "H3",
        &[],
        &[],
        Some(Rect::new(40.0, 40.0, 300.0, 60.0)),
    );
    let (width, height) = size;
    let svg = p.element(
        heading,
        "svg",
        &[("viewBox", "0 0 22 14")],
        &[("display", "inline")],
        Some(Rect::new(40.0, 44.0, width, height)),
    );
    let title = p.element(svg, "title", &[], &[], None);
    p.text(title, icon_name, Rect::new(0.0, 0.0, 0.0, 0.0));
    if let Some(words) = words {
        p.text(
            heading,
            words,
            Rect::new(40.0 + width + 4.0, 40.0, 250.0, 60.0),
        );
    }
    let after = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(40.0, 120.0, 400.0, 18.0)),
    );
    p.text(
        after,
        "The story's first line.",
        Rect::new(40.0, 120.0, 200.0, 18.0),
    );
    let mut page = build(&p.snapshot(), &mut Revisions::new());
    for media in &mut page.media {
        media.empty = true;
    }
    projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn an_icons_name_beside_a_headings_own_words_is_not_drawn_as_text() {
    // A quotation mark drawn before a quoted headline: its name is not a
    // line of the card ("double quotation mark" over or under the
    // headline). The headline reads as it is.
    let text = titled_icon_heading(
        "double quotation mark",
        (19.0, 12.0),
        Some("Pizza-throwing rivalry has gone cold but a revival offers a blueprint"),
    );
    assert!(text.contains("Pizza-throwing rivalry"), "{text}");
    assert!(!text.contains("quotation"), "{text}");
    assert!(!text.contains("double"), "{text}");
    // A drawing that is all of its heading (a logo drawn with its name as
    // its title) still reads as its name.
    let text = titled_icon_heading("Harbour Gazette", (24.0, 24.0), None);
    assert!(text.contains("Harbour Gazette"), "{text}");
}

#[test]
fn a_pictures_name_too_long_for_its_box_is_cut_on_one_row_not_broken_over_rows() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // A side strip's 40 px avatar, five cells by two rows, its picture
    // not drawn yet: its name stands in on one row, cut with `…`, never
    // broken inside a word over the box's rows (`CoolC` / `atStr`).
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/side-strip.html",
        "Side strip",
        960.0,
        400.0,
    );
    let body = p.body();
    let link = p.element(
        body,
        "A",
        &[("href", "/coolcat")],
        &[],
        Some(Rect::new(8.0, 100.0, 40.0, 40.0)),
    );
    p.image(
        link,
        "coolcat.png",
        "CoolCatStreams",
        Rect::new(8.0, 100.0, 40.0, 40.0),
    );
    let name = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(56.0, 102.0, 180.0, 18.0)),
    );
    p.text(name, "Just Chatting", Rect::new(56.0, 102.0, 96.0, 18.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let text = lines.join("\n");
    let named: Vec<&String> = lines.iter().filter(|l| l.contains("Cool")).collect();
    assert_eq!(named.len(), 1, "{text}");
    assert!(named[0].contains("Cool…"), "{text}");
    assert!(!text.contains("Streams"), "{text}");
    assert!(!text.contains("atStr"), "{text}");
}

#[test]
fn links_a_column_stacks_one_under_another_do_not_run_together() {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    // A lead's channel name and its category, two block links in a flex
    // box that stacks its items in a column (Chrome put the second under
    // the first): each on a row of its own, never run together
    // (`HarbourLightsNight swims`).
    let mut p = PageBuilder::new(
        "file:///noctiluca/fixtures/lead-column.html",
        "Lead",
        960.0,
        400.0,
    );
    let body = p.body();
    let column = p.element(
        body,
        "DIV",
        &[],
        &[("display", "flex")],
        Some(Rect::new(726.0, 74.0, 140.0, 59.0)),
    );
    let name = p.element(
        column,
        "A",
        &[("href", "/harbour")],
        &[],
        Some(Rect::new(726.0, 74.0, 87.0, 20.0)),
    );
    let strong = p.element(
        name,
        "STRONG",
        &[],
        &[("display", "inline")],
        Some(Rect::new(726.0, 75.0, 87.0, 17.0)),
    );
    p.text(strong, "HarbourLights", Rect::new(726.0, 75.0, 87.0, 17.0));
    let category = p.element(
        column,
        "A",
        &[("href", "/night-swims")],
        &[("overflow-x", "hidden")],
        Some(Rect::new(726.0, 94.0, 140.0, 20.0)),
    );
    p.text(category, "Night swims", Rect::new(726.0, 95.0, 87.0, 17.0));
    let count = p.element(
        column,
        "P",
        &[],
        &[],
        Some(Rect::new(726.0, 113.0, 85.0, 20.0)),
    );
    p.text(count, "8.6K viewers", Rect::new(726.0, 114.0, 85.0, 17.0));
    let page = build(&p.snapshot(), &mut Revisions::new());
    let lines: Vec<String> = projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect();
    let text = lines.join("\n");
    let at = |t: &str| {
        lines
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t}: {text}"))
    };
    assert!(!text.contains("LightsNight"), "{text}");
    assert!(at("HarbourLights") < at("Night swims"), "{text}");
    assert!(at("Night swims") < at("8.6K viewers"), "{text}");
}

/// A carousel card: a heading over a picture whose load is pending (or,
/// `empty`, ended with nothing to show),
/// with an alt text longer than the picture's box is wide.
fn card_with_unloaded_picture(empty: bool) -> Vec<String> {
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    let mut p = PageBuilder::new("file:///noctiluca/fixtures/card.html", "Card", 960.0, 400.0);
    let body = p.body();
    let heading = p.element(
        body,
        "H3",
        &[],
        &[],
        Some(Rect::new(40.0, 40.0, 360.0, 18.0)),
    );
    p.text(
        heading,
        "The other sister: a costume drama",
        Rect::new(40.0, 40.0, 270.0, 18.0),
    );
    p.image(
        body,
        "/still.jpg",
        "Two people, in period costume, smile while cutting their wedding cake at a long table",
        Rect::new(40.0, 70.0, 360.0, 180.0),
    );
    let after = p.element(
        body,
        "P",
        &[],
        &[],
        Some(Rect::new(40.0, 260.0, 360.0, 18.0)),
    );
    p.text(
        after,
        "This is belting TV",
        Rect::new(40.0, 260.0, 150.0, 18.0),
    );
    let mut page = build(&p.snapshot(), &mut Revisions::new());
    for media in &mut page.media {
        media.empty = empty;
    }
    projection(&page, 120, (8.0, 18.0), &Marks::default())
        .iter()
        .map(|l| l.plain().trim_end().to_string())
        .collect()
}

#[test]
fn a_pictures_alt_text_is_one_cut_row_in_its_box_not_a_paragraph() {
    // The picture's box is 45 columns; its alt text is longer. Pending or
    // ended with nothing to show, the alt text is one row, cut with `…`,
    // inside the box's columns: never wrapped into a paragraph of prose.
    for empty in [false, true] {
        let lines = card_with_unloaded_picture(empty);
        let alt: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains("period") || l.contains("wedding") || l.contains("table"))
            .collect();
        assert_eq!(alt.len(), 1, "empty={empty}: {lines:#?}");
        assert!(alt[0].contains("Two people"), "{lines:#?}");
        assert!(alt[0].trim_end().ends_with('…'), "{lines:#?}");
        let start = alt[0].find("Two").unwrap();
        assert!(start >= 5, "the alt text starts in the box: {lines:#?}");
        assert!(
            unicode_width(alt[0].trim_end()) <= 5 + 45,
            "the alt text keeps to the box's columns: {lines:#?}"
        );
        assert!(lines.iter().any(|l| l.contains("belting")));
    }
}

fn unicode_width(s: &str) -> usize {
    s.chars().count()
}

#[test]
fn reader_mode_names_a_picture_only_by_words_it_has_once() {
    // tests/fixtures/figures.html: a picture with no alt text, one whose
    // alt text starts with the credit drawn over it, one whose caption
    // says what its alt text says, and a small badge icon with a long alt
    // text. Reader mode used to write "image" under the first, "image:
    // Agency Photo Women on…" under the second, the credit as a paragraph
    // of its own, the third's words twice, and the badge's alt as a line.
    for pictures in [false, true] {
        let marks = Marks {
            pictures,
            ..Marks::default()
        };
        let text = text_of(&reader(&page("figures"), 100, &marks));
        let joined = text.join("\n");
        assert!(
            !text.iter().any(|l| l.trim() == "image"),
            "a bare name: {joined}"
        );
        assert!(!joined.contains("Agency Photo Women"), "{joined}");
        assert!(
            !joined.contains("featured story"),
            "an icon's alt: {joined}"
        );
        // Alt text is for a picture that cannot be drawn.
        assert_eq!(
            joined.contains("image: Women on the pier hold lanterns"),
            !pictures,
            "{joined}"
        );
        assert_eq!(joined.contains("image:"), !pictures, "{joined}");
        // The credit, once, right under the caption.
        let caption = text
            .iter()
            .position(|l| l.contains("Crowds gathered on the pier"))
            .unwrap_or_else(|| panic!("no caption: {joined}"));
        assert_eq!(text[caption + 1].trim(), "Agency Photo", "{joined}");
        assert_eq!(joined.matches("Agency Photo").count(), 1, "{joined}");
        assert_eq!(
            joined.matches("A wave breaking blue on the sand").count(),
            1,
            "{joined}"
        );
        // Every picture keeps its place.
        assert_eq!(joined.matches("<media").count(), 4, "{joined}");
    }
    // Picture descriptions on (the `captions` adaptation): a drawn
    // picture's alt text is read under it too; not an icon's, and not
    // one its caption already says.
    let marks = Marks {
        pictures: true,
        ..captions()
    };
    let joined = text_of(&reader(&page("figures"), 100, &marks)).join("\n");
    assert!(
        joined.contains("image: Women on the pier hold lanterns"),
        "{joined}"
    );
    assert!(!joined.contains("featured story"), "{joined}");
    assert_eq!(
        joined.matches("A wave breaking blue on the sand").count(),
        1,
        "{joined}"
    );
}

#[test]
fn a_link_set_on_a_headings_line_stays_at_its_row_end_beside_a_figure() {
    // tests/fixtures/heading-links.html: section headings each with a
    // small "edit" link after their words, on the heading's line, in a
    // section that holds a floated figure (so the section's boxes are
    // stacked by figure-flow). The link stood on a row of its own, above
    // or under its heading.
    // As the app lays a page out: with the source's relationships.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/heading-links.json");
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let lines: Vec<String> =
        noctiluca::__private::layout::project_source(&source, 100, (8.0, 18.0), &Marks::default())
            .lines
            .iter()
            .map(Line::plain)
            .collect();
    for name in [
        "Life",
        "Light at night",
        "Shells",
        "Weed",
        "Crabs",
        "Birds",
        "Storms",
        "Rock",
    ] {
        let row = lines
            .iter()
            .find(|l| l.trim_start().starts_with(name))
            .unwrap_or_else(|| panic!("no {name}: {lines:#?}"));
        let after = &row[row.find(name).unwrap() + name.len()..];
        // (In the brackets the page's style sheet sets around it.)
        assert!(
            after.trim_start().starts_with("[edit]"),
            "{name}'s edit link is not on its row: {lines:#?}"
        );
    }
    assert!(
        !lines.iter().any(|l| l.trim() == "[edit]"),
        "a link alone on a row: {lines:#?}"
    );
}

#[test]
fn a_button_that_holds_only_a_small_picture_is_that_picture_in_its_line() {
    // tests/fixtures/chat-badges.html: a chat whose badges and emotes are
    // buttons holding only their picture, with long alt texts. They read
    // as their alt text in brackets mid-line ("[Harbour Master Founder
    // badge]", "[WaveLaugh]").
    // (Pictures drawn in a graphics protocol, in cells, and not at all.)
    for (pictures, graphics) in [(true, true), (true, false), (false, false)] {
        let marks = Marks {
            pictures,
            graphics,
            ..Marks::default()
        };
        let projected =
            noctiluca::__private::layout::project(&page("chat-badges"), 100, (8.0, 18.0), &marks);
        let text: Vec<String> = projected.lines.iter().map(Line::plain).collect();
        let joined = text.join("\n");
        assert!(!joined.contains("badge]"), "{joined}");
        assert!(!joined.contains("[WaveLaugh]"), "{joined}");
        assert!(
            !joined.contains("Twelve-Month Subscriber (One-Year"),
            "{joined}"
        );
        // The author's name, a button among the line's words, reads as
        // its words, not as a bracketed face, and still works.
        assert!(
            joined.contains("ada : the tide") || joined.contains("ada: the tide"),
            "{joined}"
        );
        assert!(!joined.contains("[ada]"), "{joined}");
        assert!(joined.contains("look at that"), "{joined}");
        // The message box's placeholder, drawn by the page over the box,
        // is not read a second time beside the box's face.
        assert_eq!(joined.matches("Say something").count(), 1, "{joined}");
        // Each is a picture in its line (drawn over its cells where
        // pictures are), that still works as its button. Where pictures
        // are not drawn in a graphics protocol, a badge before the author
        // with a long name says nothing (the `badge-text` rule: two cells
        // of half blocks do not show it); the emote keeps its cells.
        assert!(!joined.contains("Harbour Master"), "{joined}");
        assert_eq!(
            projected.inline.len(),
            if graphics { 3 } else { 1 },
            "{joined}"
        );
        for (region, _) in &projected.inline {
            let line = &projected.lines[region.row];
            assert!(
                noctiluca::__private::layout::control_at(line, region.column).is_some(),
                "{joined}"
            );
        }
    }
}

#[test]
fn a_buttons_face_says_what_it_shows_and_a_long_name_is_cut() {
    // tests/fixtures/icon-buttons.html: buttons named by long aria-labels
    // drew those names as faces ("[Open Sections menu dropdown]"), and an
    // editor's toolbar of icon buttons with no names drew empty "[]".
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/icon-buttons.json");
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let projected =
        noctiluca::__private::layout::project_source(&source, 100, (8.0, 18.0), &Marks::default());
    // The masthead is pinned: its lines, then the page's.
    let joined = projected
        .pinned
        .iter()
        .flat_map(|p| p.lines.iter())
        .chain(&projected.lines)
        .map(Line::plain)
        .collect::<Vec<_>>()
        .join("\n");
    for long in [
        "Open Sections menu",
        "Open Theme selection",
        "Sign in dialog",
        "with your friends",
    ] {
        assert!(!joined.contains(long), "{long}: {joined}");
    }
    for face in ["[Sections]", "[Theme]", "[Sign In]"] {
        assert!(joined.contains(face), "{face}: {joined}");
    }
    assert!(!joined.contains("[]"), "{joined}");
    for glyph in ["H", "B", "I", "❝", "☰"] {
        assert!(
            joined.lines().any(|l| l
                .split_whitespace()
                .any(|w| w.trim_matches(['[', ']']) == glyph)),
            "{glyph}: {joined}"
        );
    }
    // The names stay the names, for hints and lists.
    let names: Vec<&str> = source
        .page()
        .controls
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert!(names.contains(&"Open Sections menu dropdown"), "{names:?}");
    assert!(names.contains(&"Bold"), "{names:?}");
}

#[test]
fn a_two_row_thumbnail_starts_on_the_row_of_the_line_beside_it() {
    // A chapter's 52 by 28 thumbnail with its line centred beside it: the
    // thumbnail's top (274 px, row 15.2) and the line's (281 px, row
    // 15.6) round to two rows, and the thumbnail drew a row under its
    // text. Whatever the offset, the line is on the thumbnail's first row.
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    for offset in [0.0, 221.0, 3.0, 9.0] {
        let mut p = PageBuilder::new(
            "file:///noctiluca/fixtures/chapter-row.html",
            "Chapters",
            960.0,
            900.0,
        );
        let body = p.body();
        let above = p.element(
            body,
            "P",
            &[],
            &[],
            Some(Rect::new(528.0, 234.0 + offset, 30.0, 14.0)),
        );
        p.text(above, "4K", Rect::new(528.0, 234.0 + offset, 14.0, 14.0));
        p.image(
            body,
            "thumb.png",
            "",
            Rect::new(532.0, 274.0 + offset, 52.0, 28.0),
        );
        let line = p.element(
            body,
            "P",
            &[],
            &[],
            Some(Rect::new(596.0, 281.0 + offset, 94.0, 14.0)),
        );
        p.text(
            line,
            "Matching chapter",
            Rect::new(596.0, 281.0 + offset, 94.0, 14.0),
        );
        let page = build(&p.snapshot(), &mut Revisions::new());
        let lines: Vec<String> = projection(&page, 120, (8.0, 18.0), &Marks::default())
            .iter()
            .map(Line::plain)
            .collect();
        let text = lines.join("\n");
        let at = lines
            .iter()
            .position(|l| l.contains("Matching chapter"))
            .unwrap();
        let first = lines.iter().position(|l| l.contains('░')).unwrap();
        assert_eq!(at, first, "{offset}: {text}");
    }
}

#[test]
fn a_duration_over_a_captured_thumbnail_is_drawn_once() {
    // A thumbnail whose picture is Chrome's pixels of its box already
    // shows the duration the page draws over it: the duration drawn in
    // its cells too stood over its own picture a few pixels off ("0:00"
    // twice). Over a picture read from its file, the text is drawn.
    use noctiluca::__private::layout::project;
    for (captured, pictures) in [(false, true), (true, true), (true, false)] {
        let mut page = page("overlays");
        let m = page
            .media
            .iter()
            .position(|m| m.alt.starts_with("Harbour at dusk"))
            .unwrap();
        page.media[m].picture = Some(rich_intuituive::Picture::new(rich_art::Raster::from(
            image::DynamicImage::new_rgba8(40, 20),
        )));
        page.media[m].captured = captured;
        let marks = Marks {
            pictures,
            ..captions()
        };
        let projection = project(&page, 100, (8.0, 18.0), &marks);
        let text: String = projection
            .lines
            .iter()
            .map(Line::plain)
            .collect::<Vec<_>>()
            .join("\n");
        // Without pictures the duration is all there is of it: it stays.
        assert_eq!(text.contains("1:02:33"), !(captured && pictures), "{text}");
        // The other overlays stay.
        assert!(text.contains("LIVE"), "{text}");
    }
}

#[test]
fn a_links_duration_inside_a_captured_thumbnail_is_drawn_once() {
    // The thumbnail's link holds the picture and its duration badge,
    // which the snapshot does not set over the picture: the duration was
    // drawn as text on the picture's rows, over a still of Chrome's
    // pixels that shows it already.
    use noctiluca::__private::engine::Rect;
    use noctiluca::__private::testing::PageBuilder;
    for (captured, pictures) in [(false, true), (true, true), (true, false)] {
        let mut p = PageBuilder::new(
            "file:///noctiluca/fixtures/thumbs.html",
            "Thumbs",
            960.0,
            900.0,
        );
        let body = p.body();
        let link = p.element(
            body,
            "A",
            &[("href", "/watch")],
            &[],
            Some(Rect::new(96.0, 112.0, 412.0, 231.0)),
        );
        p.image(link, "thumb.jpg", "", Rect::new(96.0, 112.0, 412.0, 231.0));
        let badge = p.element(
            link,
            "DIV",
            &[],
            &[],
            Some(Rect::new(472.0, 318.0, 32.0, 18.0)),
        );
        p.text(badge, "2:29", Rect::new(476.0, 320.0, 24.0, 14.0));
        let mut page = build(&p.snapshot(), &mut Revisions::new());
        let mut img = image::RgbaImage::new(40, 20);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = image::Rgba([(x * 6) as u8, (y * 12) as u8, 90, 255]);
        }
        page.media[0].picture = Some(rich_intuituive::Picture::new(rich_art::Raster::from(
            image::DynamicImage::ImageRgba8(img),
        )));
        page.media[0].captured = captured;
        let marks = Marks {
            pictures,
            ..Marks::default()
        };
        let text = projection(&page, 120, (8.0, 18.0), &marks)
            .iter()
            .map(Line::plain)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(text.contains("2:29"), !(captured && pictures), "{text}");
    }
}

/// The plain lines of a saved fixture's projection as the app lays it out
/// (with the source's relationships), pinned strips first.
fn source_lines(name: &str, columns: u16) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/snapshots/{name}.json"));
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let projected = noctiluca::__private::layout::project_source(
        &source,
        columns,
        (8.0, 18.0),
        &Marks::default(),
    );
    projected
        .pinned
        .iter()
        .flat_map(|p| p.lines.iter())
        .chain(&projected.lines)
        .map(Line::plain)
        .collect()
}

#[test]
fn a_wrapping_flex_row_of_links_stays_one_line() {
    // tests/fixtures/flex-chips.html: a header's nav of padded links, each
    // a flex box, in a wrapping flex row; a card's facts row of block
    // spans and a block link, and its row of block links. Chrome draws
    // each row as one line; the projection put each piece on a row of its
    // own, one under another, the nav running into the card.
    let lines = source_lines("flex-chips", 100);
    let joined = lines.join("\n");
    let nav = lines
        .iter()
        .find(|l| l.contains("Notices"))
        .unwrap_or_else(|| panic!("{joined}"));
    for name in ["Tides", "Log", "Charts", "Crew"] {
        assert!(
            nav.contains(name),
            "{name} is not on the nav's row:\n{joined}"
        );
    }
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Source") && l.contains("Listing")),
        "{joined}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("214 downloads") && l.contains("2 reviews written")),
        "{joined}"
    );
    // Pill buttons taller than their line are faces on one row, not
    // narrow cards one under another.
    assert!(
        lines.iter().any(|l| l.contains("Follow along")
            && l.contains("+ Tides")
            && l.contains("+ Log")
            && l.contains("+ Crew")),
        "{joined}"
    );
}

#[test]
fn a_closed_details_shows_its_summary_only() {
    // tests/fixtures/details.html: listing cards ending in a closed
    // <details> (a definition list and a table under its summary), and an
    // open one. Chrome's snapshot gives a closed details' content boxes
    // where it was last laid out, and the projection drew it over the next
    // card; reader mode read it as text.
    let projected = source_lines("details", 100).join("\n");
    let read = text_of(&reader(&page("details"), 100, &Marks::default())).join("\n");
    for joined in [&projected, &read] {
        assert!(joined.contains("Details and every version"), "{joined}");
        for hidden in [
            "Hidden licence",
            "Hidden source",
            "Hidden version",
            "Status",
        ] {
            assert!(!joined.contains(hidden), "{hidden}: {joined}");
        }
        assert!(joined.contains("Shown words about tides."), "{joined}");
    }
    // The cards stay in order, each title on a row of its own.
    let lines = source_lines("details", 100);
    let row = |text: &str| lines.iter().position(|l| l.trim() == text);
    assert!(row("Lantern pack") < row("Buoy theme"), "{projected}");
    assert!(row("Buoy theme") < row("Tide charts"), "{projected}");
}

#[test]
fn padded_inline_code_keeps_its_punctuation_close() {
    // tests/fixtures/inline-code.html: a docs theme's padded inline code
    // against punctuation. The padding is a gap in Chrome's pixels, and it
    // was read as a space: "lantern.toml ):", "( UPSTREAM.toml",
    // "glow 's", "lantern ,".
    let projected = source_lines("inline-code", 100).join("\n");
    let read = text_of(&reader(&page("inline-code"), 100, &Marks::default())).join("\n");
    for joined in [&projected, &read] {
        for close in [
            "api/lantern.toml):",
            "(UPSTREAM.toml),",
            ".lamp;",
            "glow's config.toml,",
            "wick.json,",
            "--dump.",
            "Python's lantern, ported",
        ] {
            assert!(joined.contains(close), "{close}: {joined}");
        }
        // Spaces the page has stay.
        assert!(joined.contains("run glow then dim to see"), "{joined}");
    }
}

#[test]
fn a_code_views_transparent_textarea_leaves_the_coloured_lines() {
    // tests/fixtures/code-view.html: a code host's file view, its lines
    // coloured spans beside their numbers, under a read-only textarea of
    // the same text in transparent ink. The projection drew the
    // textarea's plain text, and the coloured lines under it, pushed down.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/code-view.json");
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let projected =
        noctiluca::__private::layout::project_source(&source, 100, (8.0, 18.0), &Marks::default());
    let text: Vec<String> = projected.lines.iter().map(Line::plain).collect();
    let joined = text.join("\n");
    assert_eq!(joined.matches("pub fn glow").count(), 1, "{joined}");
    let row = text.iter().position(|l| l.contains("pub fn glow")).unwrap();
    // Beside its number, in the page's colours, each line a row under
    // the one before, with its indent.
    assert!(text[row].trim_start().starts_with('2'), "{joined}");
    assert!(
        text[row - 1].trim_start().starts_with("1   // A lamp"),
        "{joined}"
    );
    assert!(
        text[row + 1].trim_start().starts_with("3       level."),
        "{joined}"
    );
    assert!(text[row + 2].trim_start().starts_with("4   }"), "{joined}");
    let glow = projected.lines[row]
        .spans
        .iter()
        .find(|s| s.text.contains("glow"))
        .unwrap();
    assert!(!glow.style.is_empty(), "{:?}", projected.lines[row]);
    // The textarea is still a control (a click on the code selects).
    assert!(
        source
            .page()
            .controls
            .iter()
            .any(|c| c.name == "file content")
    );
}

#[test]
fn a_tabs_count_for_screen_readers_stays_beside_its_label() {
    // tests/fixtures/tab-counters.html: a tab bar, each tab a block link
    // in a flex row: its label, a counter pill, and the count again in a
    // visually hidden span. Each count drew a row under its label, and the
    // tabs fell down the screen as a staircase.
    let lines = source_lines("tab-counters", 100);
    let joined = lines.join("\n");
    let row = lines
        .iter()
        .find(|l| l.contains("Conversation"))
        .unwrap_or_else(|| panic!("{joined}"));
    for tab in [
        "Conversation (9)",
        "Commits (21)",
        "Checks (37)",
        "Files changed (101)",
    ] {
        assert!(row.contains(tab), "{tab}: {joined}");
    }
}

#[test]
fn a_players_terminal_text_over_its_canvas_is_drawn_once() {
    // tests/fixtures/tape-player.html: a terminal recording's player, a
    // canvas and, positioned over it, a `pre` of the terminal's lines in a
    // small font. With pictures drawn the player is its picture, Chrome's
    // pixels, lines and all; its lines were drawn again under it, out of
    // their columns. Without pictures they are read as text.
    for pictures in [true, false] {
        let mut page = page("tape-player");
        let mut img = image::RgbaImage::new(40, 20);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = image::Rgba([(x * 6) as u8, (y * 12) as u8, 90, 255]);
        }
        page.media[0].picture = Some(rich_intuituive::Picture::new(rich_art::Raster::from(
            image::DynamicImage::ImageRgba8(img),
        )));
        page.media[0].captured = true;
        let marks = Marks {
            pictures,
            graphics: pictures,
            ..Marks::default()
        };
        let text = projection(&page, 100, (8.0, 18.0), &marks)
            .iter()
            .map(Line::plain)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(text.contains("Tiny drifters of the"), !pictures, "{text}");
        assert!(text.contains("After the recording"), "{text}");
    }
}

#[test]
fn a_diffs_generated_line_numbers_and_markers_are_read() {
    // tests/fixtures/diff-table.html: a diff table whose line numbers and
    // `+` and `-` markers are the style sheet's generated content. None
    // was read: the lines had no numbers and added and removed lines
    // looked alike. An icon font's glyph set the same way is not text.
    for joined in [
        source_lines("diff-table", 100).join("\n"),
        text_of(&reader(&page("diff-table"), 100, &Marks::default())).join("\n"),
    ] {
        let row = |words: &str| {
            joined
                .lines()
                .find(|l| l.contains(words))
                .unwrap_or_else(|| panic!("{words}: {joined}"))
                .to_string()
        };
        let removed = row("dim();");
        let added = row("shine();");
        assert!(removed.contains('8') && removed.contains('-'), "{joined}");
        assert!(added.contains('8') && added.contains('+'), "{joined}");
        assert!(row("fn glow()").contains('7'), "{joined}");
        assert!(!joined.contains('\u{e900}'), "{joined}");
    }
}

#[test]
fn a_diffs_lines_are_on_consecutive_rows() {
    // tests/fixtures/diff-rows.html: a diff's table, its rows 24 px
    // apart (a row and a third). Each line of code is on the row under
    // the line before it: rounded from Chrome's pixels, every third line
    // had a blank row after it.
    for columns in [80, 100, 120] {
        let lines = source_lines("diff-rows", columns);
        let first = lines
            .iter()
            .position(|l| l.contains("fn tide"))
            .unwrap_or_else(|| panic!("{lines:#?}"));
        for (k, words) in [
            "fn tide",
            "let moon",
            "if moon.full() {",
            "rise(2);",
            "moon.new()",
            "rise(3);",
            "glow();",
            "} else {",
            "fall(1);",
        ]
        .iter()
        .enumerate()
        {
            assert!(
                lines[first + k].contains(words),
                "{columns} columns, line {k}: {lines:#?}"
            );
        }
    }
}

#[test]
fn a_diffs_lines_keep_their_indent() {
    // tests/fixtures/diff-rows.html and diff-table.html: a diff's code
    // cells keep their spaces (`white-space: pre-wrap`); an added or
    // removed line's sign is set in the cell's padding, as a box of its
    // own or as generated content. Each line's code starts as far right
    // of the first line's as its indent says, signed or not: collapsed
    // like a paragraph's spaces, every line started at the left edge.
    for (name, lines) in [
        (
            "diff-rows",
            vec![
                ("fn tide", 0),
                ("let moon", 4),
                ("if moon.full() {", 4),
                ("rise(2);", 8),
                ("if moon.full() ||", 4),
                ("glow();", 8),
                ("} else {", 4),
                ("fall(1);", 8),
            ],
        ),
        (
            "diff-table",
            vec![("fn glow", 0), ("dim();", 4), ("shine();", 4)],
        ),
    ] {
        for columns in [80, 120] {
            let rows = source_lines(name, columns);
            let column = |words: &str| {
                rows.iter()
                    .find_map(|l| l.find(words).map(|at| l[..at].chars().count()))
                    .unwrap_or_else(|| panic!("{words}: {rows:#?}"))
            };
            let left = column(lines[0].0);
            for (words, indent) in &lines {
                assert_eq!(
                    column(words),
                    left + indent,
                    "{name} at {columns} columns, {words}: {rows:#?}"
                );
            }
        }
    }
}

#[test]
fn a_wrapped_line_of_code_hangs_under_its_text() {
    // tests/fixtures/diff-rows.html: the last added line is too long for
    // its row. The row it continues on starts under the line's own first
    // word, past its sign and indent: at the cell's left edge it read as
    // a new line with no sign and no indent.
    for columns in [80, 100, 120] {
        let rows = source_lines("diff-rows", columns);
        let first = rows
            .iter()
            .position(|l| l.contains("// The spring tide"))
            .unwrap_or_else(|| panic!("{rows:#?}"));
        let column = |row: &str, words: &str| row[..row.find(words).unwrap()].chars().count();
        let next = &rows[first + 1];
        let start = next
            .chars()
            .position(|c| !c.is_whitespace())
            .unwrap_or_else(|| panic!("{rows:#?}"));
        assert!(!rows[first].contains("on the day."), "{rows:#?}");
        assert_eq!(
            start,
            column(&rows[first], "// The spring tide"),
            "{columns} columns: {rows:#?}"
        );
    }
}

#[test]
fn a_rails_icons_read_as_their_names_in_cells() {
    // tests/fixtures/guide-rail.html: a guide rail collapsed to its
    // icons, each a link round a 24 px drawing, named by its aria-label
    // (its label is in the page, not laid out). Three cells cannot show
    // a house: in cells each icon reads as its name, in the icon's own
    // box, running on over the free cells before the cards and cut there.
    // The cards beside the rail stay where they were.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/guide-rail.json");
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let lines = |columns: u16, marks: &Marks| -> Vec<String> {
        noctiluca::__private::layout::project_source(&source, columns, (8.0, 18.0), marks)
            .lines
            .iter()
            .map(Line::plain)
            .collect()
    };
    for columns in [100, 120] {
        let rows = lines(columns, &Marks::default());
        let all = rows.join("\n");
        let row = |words: &str| {
            rows.iter()
                .find(|l| l.trim_start().starts_with(words))
                .unwrap_or_else(|| panic!("{words}: {all}"))
        };
        for name in ["Home", "Clips", "You"] {
            row(name);
        }
        // The long name is cut before the thumbnail, a cell clear of it.
        let long = row("Subscri");
        assert!(long.contains("… ░"), "{all}");
        // The first card: its title on the thumbnail's first row, beside
        // the rail's first name, as with the icons drawn.
        assert!(row("Home").contains("The glowing tide at night"), "{all}");
        // A tick after a channel's name reads as its name too.
        assert!(all.contains("Glow Studio Verified"), "{all}");
    }
    // With a graphics protocol the icons are drawn: no names.
    let drawn = Marks {
        pictures: true,
        graphics: true,
        ..Marks::default()
    };
    let all = lines(100, &drawn).join("\n");
    assert!(!all.contains("Home") && !all.contains("Verified"), "{all}");
    // And with the rule off, they are pictures in cells.
    let mut off = Marks::default();
    off.adapt = off.adapt.apply("-badge-text").unwrap();
    assert!(!lines(100, &off).join("\n").contains("Home"));
}

#[test]
fn an_evenly_spaced_lists_items_are_on_consecutive_rows() {
    // tests/fixtures/contents-list.html: a contents list beside its
    // article, its links 28 px apart (12 px between their text: more
    // than half a row, less than a blank one). Each item is on the row
    // under the item before it; rounded from Chrome's pixels, every
    // other gap was a blank row. The card under the page, a list item
    // whose lines are of several sizes set unevenly apart, keeps its
    // rows.
    for columns in [100, 120] {
        let lines = source_lines("contents-list", columns);
        let at = |words: &str| {
            lines
                .iter()
                .position(|l| l.trim_start().starts_with(words))
                .unwrap_or_else(|| panic!("{words}: {lines:#?}"))
        };
        let first = at("Main root");
        for (k, words) in [
            "Main root",
            "Document metadata",
            "Sectioning root",
            "Content sectioning",
            "Text content",
            "Inline text semantics",
            "Obsolete and deprecated",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(at(words), first + k, "{columns} columns: {lines:#?}");
        }
        // (The wrapped item takes one row or two.)
        assert!(at("Forms") <= first + 8, "{lines:#?}");
        assert_eq!(at("See also"), at("Forms") + 1, "{lines:#?}");
        assert!(
            at("Cuts the wick level.") > at("Wick trimmer") + 1,
            "{lines:#?}"
        );
    }
}

#[test]
fn a_counts_icon_reads_as_the_word_its_link_is_named_with() {
    // tests/fixtures/count-icons.html: rows of counts, each a link round
    // an unnamed drawing and a number, the link named for both (`12
    // forks in …`) by an aria-label, an aria-labelledby tooltip that is
    // not laid out, or a title. The icon reads as the word or two of the
    // name after the number; dropped as decoration, the row was numbers
    // that said nothing. A link whose name does not start with what it
    // shows keeps its number alone.
    for columns in [80, 100, 120] {
        let lines = source_lines("count-icons", columns);
        let all = lines.join("\n");
        assert!(
            all.contains("Rust • forks 12 • stars 340 • pull requests 7 • Updated 3 days ago"),
            "{all}"
        );
        assert!(all.contains("| comments 58 |"), "{all}");
        assert!(!all.contains("Share"), "{all}");
    }
}

#[test]
fn a_row_too_long_for_its_card_wraps_under_the_cards_edge() {
    // tests/fixtures/count-row-card.html: a card's row of counts, which
    // fits its card in Chrome and is longer in cells (each icon reads as
    // a word). It goes onto a second row from the card's left edge, the
    // column its description starts in: moved left to fit on one row, it
    // stood out of its card, in the gutter before the sidebar.
    for columns in [100, 120] {
        let lines = source_lines("count-row-card", columns);
        let all = lines.join("\n");
        let column = |words: &str| {
            lines
                .iter()
                .find_map(|l| l.find(words).map(|at| l[..at].chars().count()))
                .unwrap_or_else(|| panic!("{words}: {all}"))
        };
        let card = column("Keeps a lantern");
        assert_eq!(column("Rust •"), card, "{columns} columns: {all}");
        assert!(all.contains("forks 16k • stars 122k"), "{all}");
        // What does not fit starts a row at the card's edge too.
        let rest = lines
            .iter()
            .find(|l| l.contains("Updated 6 minutes ago") && !l.contains("Rust"))
            .unwrap_or_else(|| panic!("{all}"));
        assert_eq!(
            rest.chars().position(|c| !c.is_whitespace()),
            Some(card),
            "{columns} columns: {all}"
        );
    }
}

#[test]
fn an_icons_name_is_its_links_face_and_keeps_its_zero_width_characters() {
    // tests/fixtures/icon-names.html, guide-rail.html and small-icons.html:
    // links round a small drawing alone (an inline SVG, or an image whose
    // source is one). The name the icon reads as is the link's face: its
    // cells carry the link's control, so a click or a hint on them is the
    // link's, as on the icon's cells with `badge-text` off; painted with
    // no control, a rail's links could not be clicked. And a character
    // with no width (an accent written apart, a variation selector, a
    // joiner) stays with the one before it: the painting stopped at it,
    // and `Cafe\u{301} menu` read `Cafe`.
    let projected = |name: &str, columns: u16| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/snapshots/{name}.json"));
        let source =
            noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
        let projection = noctiluca::__private::layout::project_source(
            &source,
            columns,
            (8.0, 18.0),
            &Marks::default(),
        );
        (source, projection)
    };
    // Each name's cells are its link's: the control at its first and last
    // cell is a link of that address.
    for (fixture, name, href) in [
        ("icon-names", "Home", "#home"),
        ("icon-names", "Cafe\u{301} menu", "#cafe"),
        ("guide-rail", "Clips", "#clips"),
        ("guide-rail", "Subscri…", "#following"),
        ("small-icons", "Account", "#account"),
    ] {
        let (source, projection) = projected(fixture, 100);
        let lines: Vec<&Line> = projection
            .pinned
            .iter()
            .flat_map(|p| p.lines.iter())
            .chain(&projection.lines)
            .collect();
        let (line, at) = lines
            .iter()
            .find_map(|l| l.plain().find(name).map(|at| (*l, at)))
            .unwrap_or_else(|| panic!("{fixture}: {name}"));
        let first = rich::cells::cell_len(&line.plain()[..at]);
        let last = first + rich::cells::cell_len(name) - 1;
        for column in [first, last] {
            let control = noctiluca::__private::layout::control_at(line, column)
                .unwrap_or_else(|| panic!("{fixture}: no control under {name} at {column}"));
            let control = &source.page().controls[control];
            assert!(
                control.href.as_deref().is_some_and(|h| h.ends_with(href)),
                "{fixture}: {name} is {control:?}"
            );
        }
    }
    // The names with a zero-width character, whole.
    let (_, projection) = projected("icon-names", 100);
    let all: Vec<String> = projection.lines.iter().map(Line::plain).collect();
    for name in [
        "Cafe\u{301} menu",
        "\u{2600}\u{fe0e} deck",
        "Tea\u{200d}room",
    ] {
        assert!(all.iter().any(|l| l.contains(name)), "{name:?}: {all:#?}");
    }
}

#[test]
fn a_floated_picture_is_a_float_the_text_and_list_run_beside() {
    // tests/fixtures/float-list.html: a mascot floated right in an empty
    // paragraph, then an introduction and a list. The picture is a float
    // as a floated box is: it starts level with the introduction, which
    // wraps beside it, and the list runs beside it too. Taken for a plain
    // picture, it started under the introduction's first line, which ran
    // across its columns.
    for columns in [80, 100] {
        let lines = source_lines("float-list", columns);
        let joined = lines.join("\n");
        let at = |text: &str| {
            lines
                .iter()
                .position(|l| l.contains(text))
                .unwrap_or_else(|| panic!("{text}:\n{joined}"))
        };
        assert!(
            lines[at("The lantern kit is a set")].contains('░'),
            "{joined}"
        );
        assert!(
            lines[at("A wick trimmer")].contains('░')
                || lines[at("A wick trimmer")].contains("The kit"),
            "{joined}"
        );
        let picture = lines.iter().rposition(|l| l.contains('░')).unwrap();
        assert!(at("A glass chimney") <= picture, "{joined}");
    }
}

#[test]
fn a_float_hanging_out_of_its_wrapper_keeps_what_follows_in_reading_order() {
    // tests/fixtures/float-wrapper.html: float-list.html with the floated
    // picture and the introduction in one short wrapper the picture hangs
    // out of. The picture runs beside the list; it does not hold the rest
    // of the list under its height, after the paragraph that follows it.
    for columns in [80, 100, 120] {
        let lines = source_lines("float-wrapper", columns);
        let joined = lines.join("\n");
        let at = |text: &str| {
            lines
                .iter()
                .position(|l| l.contains(text))
                .unwrap_or_else(|| panic!("{text}:\n{joined}"))
        };
        assert!(at("A wick trimmer") < at("A flask of oil"), "{joined}");
        assert!(at("A flask of oil") < at("A glass chimney"), "{joined}");
        assert!(at("A glass chimney") < at("Read on for how"), "{joined}");
    }
}

#[test]
fn a_bars_small_pictures_are_on_its_row_and_a_wrapped_icon_has_its_name() {
    // tests/fixtures/small-icons.html: a sticky header of icon buttons,
    // a logo, links, and two small pictures after the search button. The
    // pictures (one row each) sit on the bar's row, moved along after the
    // search button's face; before, the face pushed them onto a row of
    // their own under the bar. The toolbar's pin icon, named only by the
    // label wrapping it, takes the label's name.
    for columns in [80, 100, 120] {
        let lines = source_lines("small-icons", columns);
        let joined = lines.join("\n");
        let bar = lines
            .iter()
            .position(|l| l.contains("Docs"))
            .unwrap_or_else(|| panic!("{joined}"));
        assert!(lines[bar].contains('░'), "{joined}");
        assert!(lines[bar].find('░') > lines[bar].find("[🔍]"), "{joined}");
        assert!(
            !lines[..bar].iter().any(|l| l.contains('░')) && !lines[bar + 1].contains('░'),
            "{joined}"
        );
    }
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/small-icons.json");
    let page = noctiluca::model::build(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let names: Vec<&str> = page.media.iter().map(|m| m.alt.as_str()).collect();
    assert_eq!(names, ["Lumen", "Account", "", "Pin"]);
}

#[test]
fn a_diffs_added_and_removed_lines_keep_their_tints() {
    // tests/fixtures/diff-table.html: the removed line's cells are pale
    // red, the added line's pale green. Their text is drawn on the tint,
    // put on the terminal's side (dark on a dark terminal), its hue kept;
    // a context line has none.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/diff-table.json");
    let source =
        noctiluca::model::build_source(&snapshot_file(&path).unwrap(), &mut Revisions::new());
    let projected =
        noctiluca::__private::layout::project_source(&source, 80, (8.0, 18.0), &Marks::default());
    let style_of = |text: &str| {
        projected
            .lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.text.contains(text))
            .map(|s| s.style.clone())
            .unwrap_or_else(|| panic!("{text}"))
    };
    let ground = |style: String| -> Option<[u8; 3]> {
        let rgb = style
            .split("on rgb(")
            .nth(1)?
            .strip_suffix(')')?
            .to_string();
        let parts: Vec<u8> = rgb
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        Some([parts[0], parts[1], parts[2]])
    };
    let added = ground(style_of("shine")).expect("the added line's tint");
    let removed = ground(style_of("dim")).expect("the removed line's tint");
    assert!(added[1] > added[0] && added[1] > added[2], "{added:?}");
    assert!(
        removed[0] > removed[1] && removed[0] > removed[2],
        "{removed:?}"
    );
    assert_eq!(ground(style_of("glow")), None);
    // The tint fills the row's cells, the gaps between number and code
    // and the rest of the row included, not only under the text.
    let tinted = |text: &str| -> usize {
        projected
            .lines
            .iter()
            .find(|l| l.spans.iter().any(|s| s.text.contains(text)))
            .map(|l| {
                l.spans
                    .iter()
                    .filter(|s| s.style.contains("on rgb("))
                    .map(|s| s.text.chars().count())
                    .sum()
            })
            .unwrap_or(0)
    };
    assert!(tinted("shine") >= 60, "{}", tinted("shine"));
    assert!(tinted("dim") >= 60, "{}", tinted("dim"));
}

#[test]
fn a_cards_badges_stay_on_its_title_row() {
    // tests/fixtures/card-badges.html: cards whose title row puts the
    // name at the left and short badges at the right, centred on the
    // title's taller line. The badges' tops rounded a row under the
    // title's; at 80 columns the last card's badges were lifted a row
    // above its title, beside the card before's description.
    for columns in [80, 100, 120] {
        let lines = source_lines("card-badges", columns);
        let joined = lines.join("\n");
        for (title, badges) in [
            ("lantern-kit", "v2.1"),
            ("tide-tables", "Archived"),
            ("buoy-lights", "Template"),
        ] {
            let row = lines
                .iter()
                .find(|l| l.contains(title))
                .unwrap_or_else(|| panic!("{title}:\n{joined}"));
            assert!(row.contains(badges), "{title} without {badges}:\n{joined}");
        }
    }
}

#[test]
fn list_items_a_line_apart_have_no_blank_rows_between_them() {
    // tests/fixtures/list-24.html: items Chrome sets 24 px apart, a row
    // and a third. Their tops rounded a row apart every third item, a
    // blank row before it. Each item now starts on the row after the
    // item above it; the paragraph-like gaps between lists stay.
    for columns in [80, 100, 120] {
        let lines = source_lines("list-24", columns);
        let joined = lines.join("\n");
        let at = |text: &str| {
            lines
                .iter()
                .position(|l| l.contains(text))
                .unwrap_or_else(|| panic!("{text}:\n{joined}"))
        };
        let items = [
            "A wick trimmer",
            "A flask of oil",
            "A glass chimney",
            "Spare wicks",
            "A cloth",
            "Matches",
            "A logbook",
        ];
        for pair in items.windows(2) {
            assert_eq!(at(pair[1]), at(pair[0]) + 1, "{pair:?}:\n{joined}");
        }
        assert_eq!(at("And the last"), at("Another short item") + 1, "{joined}");
        assert!(at("Packing list") + 1 < at("A wick trimmer"), "{joined}");
    }
}

#[test]
fn a_code_blocks_toolbar_stays_over_its_code_when_the_page_moves_it() {
    // tests/fixtures/code-toolbar.html, read 100 columns wide and drawn
    // at 80: the sidebar folds into one line and the article moves left
    // and up. The code block's toolbar, positioned at its top right,
    // stood at the screen's edge, its order turned, and was packed up to
    // the heading's row. It moves with its code, on the row over it, in
    // its order.
    let lines = source_lines("code-toolbar", 80);
    let joined = lines.join("\n");
    let at = |text: &str| {
        lines
            .iter()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}:\n{joined}"))
    };
    let toolbar = at("shell [Copy]");
    assert!(toolbar > at("Fill the lamp"), "{joined}");
    assert!(toolbar < at("lantern light"), "{joined}");
    for columns in [100, 120] {
        let lines = source_lines("code-toolbar", columns);
        let joined = lines.join("\n");
        let at = |text: &str| lines.iter().position(|l| l.contains(text)).unwrap();
        assert!(at("shell [Copy]") < at("lantern light"), "{joined}");
        assert!(at("shell [Copy]") > at("Fill the lamp"), "{joined}");
    }
}
