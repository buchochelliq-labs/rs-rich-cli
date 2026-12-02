use rich::{Console, Panel, Rule, Segment, Style, Table, Text, Tree};

use super::*;

fn console() -> Console {
    Console::builder().force_terminal(false).build()
}

fn plain_lines(text: &str) -> Vec<Vec<Segment>> {
    text.lines()
        .map(|line| vec![Segment::new(line.to_string(), None)])
        .collect()
}

fn styled(text: &str, style: &str) -> Segment {
    Segment::new(text.to_string(), Some(Style::parse(style).unwrap()))
}

#[test]
fn formats_parse_name_and_cycle() {
    for format in CopyAs::ALL {
        assert_eq!(CopyAs::parse(format.name()), Some(format));
    }
    assert_eq!(CopyAs::parse(" MD "), Some(CopyAs::Markdown));
    assert_eq!(CopyAs::parse("plain"), Some(CopyAs::Text));
    assert_eq!(CopyAs::parse("pdf"), None);
    assert_eq!(CopyAs::Text.next().next().next(), CopyAs::Text);
    assert_eq!(CopyAs::default(), CopyAs::Text);
}

#[test]
fn text_trims_padding_and_blank_edges() {
    let lines = plain_lines("   \nab   \n\n  cd  \n   ");
    assert_eq!(CopyAs::Text.lines(&lines), "ab\n\n  cd");
    assert_eq!(CopyAs::Text.lines(&[]), "");
    assert_eq!(CopyAs::Markdown.lines(&plain_lines("  \n ")), "");
}

#[test]
fn inline_styles_and_links() {
    let lines = vec![vec![
        styled("bold", "bold"),
        Segment::new(" and ", None),
        styled("it", "italic"),
        Segment::new(" ", None),
        styled("gone ", "strike"),
        styled("site", "link https://example.com/a(b)"),
    ]];
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "**bold** and *it* ~~gone~~ [site](https://example.com/a%28b%29)"
    );
    assert_eq!(
        CopyAs::Html.lines(&lines),
        "<p><strong>bold</strong> and <em>it</em> <s>gone </s>\
         <a href=\"https://example.com/a(b)\">site</a></p>"
    );
}

#[test]
fn unsafe_links_keep_only_their_text() {
    let lines = vec![vec![
        styled("click", "link javascript:alert(1)"),
        Segment::new(" ", None),
        styled("rel", "link ./docs/index.html"),
        Segment::new(" ", None),
        styled("mail", "link mailto:a@b.c"),
    ]];
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "click [rel](./docs/index.html) [mail](mailto:a@b.c)"
    );
    let html = CopyAs::Html.lines(&lines);
    assert!(!html.contains("javascript"), "{html}");
}

#[test]
fn markdown_and_html_are_escaped() {
    let lines = plain_lines("a *b* [c] <d> & e|f\n# not a heading\n1. not a list");
    // The second line is not a list: the first line is not one.
    let markdown = CopyAs::Markdown.lines(&lines);
    assert!(
        markdown.starts_with("a \\*b\\* \\[c\\] \\<d\\> & e\\|f"),
        "{markdown}"
    );
    assert!(markdown.contains("\n\\# not a heading"), "{markdown}");
    let html = CopyAs::Html.lines(&plain_lines("<b>&\"'"));
    assert_eq!(html, "<p>&lt;b&gt;&amp;&quot;&#39;</p>");
}

#[test]
fn a_table_becomes_a_gfm_table_with_its_header() {
    let mut table = Table::new();
    table.add_column("name");
    table.add_column("size");
    table.add_row(&["[bold]rich[/]", "15"]);
    table.add_row(&["a|b", "[link=https://x.org]x[/link]"]);
    let markdown = CopyAs::Markdown.renderable(&console(), &table, 40);
    assert_eq!(
        markdown,
        "| name | size |\n| --- | --- |\n| **rich** | 15 |\n| a\\|b | [x](https://x.org) |"
    );
    let html = CopyAs::Html.renderable(&console(), &table, 40);
    assert_eq!(
        html,
        "<table>\n<thead>\n<tr><th>name</th><th>size</th></tr>\n</thead>\n<tbody>\n\
         <tr><td><strong>rich</strong></td><td>15</td></tr>\n\
         <tr><td>a|b</td><td><a href=\"https://x.org\">x</a></td></tr>\n</tbody>\n</table>"
    );
}

#[test]
fn a_table_with_lines_between_rows_reads_each_group_as_a_row() {
    let mut table = Table::new().show_lines(true);
    table.add_column("k");
    table.add_column("v");
    table.add_row(&["a", "one two three four"]);
    table.add_row(&["b", "2"]);
    let markdown = CopyAs::Markdown.renderable(&console(), &table, 18);
    assert_eq!(
        markdown,
        "| k | v |\n| --- | --- |\n| a | one two three four |\n| b | 2 |"
    );
}

#[test]
fn a_wrapped_cell_stays_one_row() {
    let mut table = Table::new();
    table.add_column("k");
    table.add_column("v");
    table.add_row(&["a", "one two three four"]);
    table.add_row(&["b", "2"]);
    let markdown = CopyAs::Markdown.renderable(&console(), &table, 14);
    assert_eq!(
        markdown,
        "| k | v |\n| --- | --- |\n| a | one two three four |\n| b | 2 |"
    );
}

#[test]
fn a_table_without_a_header_gets_an_empty_one() {
    let mut table = Table::new().show_header(false);
    table.add_column("k");
    table.add_column("v");
    table.add_row(&["a", "1"]);
    table.add_row(&["b", "2"]);
    let markdown = CopyAs::Markdown.renderable(&console(), &table, 20);
    assert_eq!(markdown, "| | |\n| --- | --- |\n| a | 1 |\n| b | 2 |");
}

#[test]
fn an_ascii_table_is_read_too() {
    // rich's ASCII box draws the line under the header from bar to bar.
    let lines = plain_lines(
        "+-----+-----+\n\
         | a   | b   |\n\
         |-----+-----|\n\
         | 1   | 2   |\n\
         +-----+-----+",
    );
    // Other ASCII boxes cross it at the edges.
    let lines2 = plain_lines(
        "+-----+-----+\n\
         | a   | b   |\n\
         +-----+-----+\n\
         | 1   | 2   |\n\
         +-----+-----+",
    );
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "| a | b |\n| --- | --- |\n| 1 | 2 |"
    );
    assert_eq!(
        CopyAs::Markdown.lines(&lines2),
        "| a | b |\n| --- | --- |\n| 1 | 2 |"
    );
}

#[test]
fn a_panel_becomes_a_quote_with_its_title() {
    let panel = Panel::new(Box::new(
        Text::from_markup("hello [italic]world[/]").unwrap(),
    ))
    .title("Note");
    let markdown = CopyAs::Markdown.renderable(&console(), &panel, 30);
    assert_eq!(markdown, "> **Note**\n>\n> hello *world*");
    let html = CopyAs::Html.renderable(&console(), &panel, 30);
    assert_eq!(
        html,
        "<blockquote>\n<p><strong>Note</strong></p>\n<p>hello <em>world</em></p>\n</blockquote>"
    );
}

#[test]
fn a_panel_around_a_table_nests() {
    let mut table = Table::new();
    table.add_column("x");
    table.add_row(&["1"]);
    let panel = Panel::new(Box::new(table));
    let markdown = CopyAs::Markdown.renderable(&console(), &panel, 20);
    assert_eq!(markdown, "> | x |\n> | --- |\n> | 1 |");
}

#[test]
fn a_tree_becomes_a_nested_list() {
    let mut tree = Tree::new("crates");
    let rich = tree.add("rich");
    rich.add("[link=https://x.org]table.rs[/link]");
    rich.add("text.rs");
    tree.add("ext");
    let markdown = CopyAs::Markdown.renderable(&console(), &tree, 40);
    assert_eq!(
        markdown,
        "- crates\n  - rich\n    - [table.rs](https://x.org)\n    - text.rs\n  - ext"
    );
    let html = CopyAs::Html.renderable(&console(), &tree, 40);
    assert_eq!(
        html,
        "<ul>\n<li>crates\n<ul>\n<li>rich\n<ul>\n<li><a href=\"https://x.org\">table.rs</a></li>\n\
         <li>text.rs</li>\n</ul>\n</li>\n<li>ext</li>\n</ul>\n</li>\n</ul>"
    );
}

#[test]
fn bullets_and_numbers_become_lists() {
    let lines = plain_lines(" • one\n • two\n   wrapped\n    1. inner\n    2. more\n • three");
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "- one\n- two wrapped\n  1. inner\n  2. more\n- three"
    );
    assert_eq!(
        CopyAs::Html.lines(&lines),
        "<ul>\n<li>one</li>\n<li>two wrapped\n<ol>\n<li>inner</li>\n<li>more</li>\n</ol>\n\
         </li>\n<li>three</li>\n</ul>"
    );
}

#[test]
fn rules_and_headings() {
    let rule = CopyAs::Markdown.renderable(&console(), &Rule::line(), 20);
    assert_eq!(rule, "---");
    let titled = CopyAs::Markdown.renderable(&console(), &Rule::new("Part"), 20);
    assert_eq!(titled, "---\n\n**Part**");
    let lines = vec![
        vec![styled("Title", "bold underline")],
        vec![],
        vec![styled("Sub", "underline magenta")],
        vec![],
        vec![Segment::new("body", None)],
    ];
    assert_eq!(CopyAs::Markdown.lines(&lines), "# Title\n\n## Sub\n\nbody");
    assert_eq!(
        CopyAs::Html.lines(&lines),
        "<h1>Title</h1>\n<h2>Sub</h2>\n<p>body</p>"
    );
}

#[cfg(feature = "markdown")]
#[test]
fn rich_markdown_round_trips_its_headings_and_lists() {
    let markdown = rich::markdown::Markdown::new("# Title\n\nSome *text* here.\n\n- one\n- two\n");
    let copied = CopyAs::Markdown.renderable(&console(), &markdown, 40);
    assert_eq!(copied, "# Title\n\nSome *text* here.\n\n- one\n- two");
}

#[test]
fn aligned_columns_stay_preformatted_with_their_links() {
    let lines = vec![
        vec![Segment::new("name    size", None)],
        vec![
            styled("a.txt", "link https://x.org/a"),
            Segment::new("      1", None),
        ],
    ];
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "```text\nname    size\na.txt      1\n```\n\n- [a.txt](https://x.org/a)"
    );
    assert_eq!(
        CopyAs::Html.lines(&lines),
        "<pre>name    size\n<a href=\"https://x.org/a\">a.txt</a>      1</pre>"
    );
}

#[test]
fn a_fence_is_longer_than_the_backticks_inside() {
    let lines = plain_lines("a  ```  b");
    assert_eq!(CopyAs::Markdown.lines(&lines), "````text\na  ```  b\n````");
}

#[test]
fn screen_selections() {
    let mut screen = Screen::new(10, 3);
    screen.write_lines(
        Rect::new(0, 0, 10, 3),
        &[
            vec![Segment::new("abcdefghij", None)],
            vec![Segment::new("klmnopqrst", None)],
            vec![Segment::new("uvwxyz", None)],
        ],
    );
    assert_eq!(
        CopyAs::Text.screen(&screen, Selection::All),
        "abcdefghij\nklmnopqrst\nuvwxyz"
    );
    // Reversed ends select the same.
    let range = Selection::Range {
        start: (2, 2),
        end: (8, 0),
    };
    assert_eq!(CopyAs::Text.screen(&screen, range), "ij\nklmnopqrst\nuvw");
    let block = Selection::Rect(Rect::new(1, 1, 3, 5));
    assert_eq!(CopyAs::Text.screen(&screen, block), "lmn\nvwx");
    // Off the screen: nothing.
    let away = Selection::Range {
        start: (0, 7),
        end: (3, 9),
    };
    assert_eq!(CopyAs::Text.screen(&screen, away), "");
}

#[test]
fn a_screen_keeps_wide_characters_and_links() {
    let mut screen = Screen::new(10, 1);
    screen.write_lines(
        Rect::new(0, 0, 10, 1),
        &[vec![
            Segment::new("日本 ", None),
            styled("go", "link https://x.org"),
        ]],
    );
    assert_eq!(
        CopyAs::Markdown.screen(&screen, Selection::All),
        "日本 [go](https://x.org)"
    );
}

// Code blocks read back as code only when they are drawn with a background,
// which rich's Markdown gives them with `syntax`; without it they are plain
// text and nothing tells them from prose.
#[cfg(all(feature = "markdown", feature = "syntax"))]
#[test]
fn a_rendered_markdown_document_reads_back() {
    let source = "# Report\n\nSee [the docs](https://example.com) for **more**.\n\n\
                  ## Results\n\n| check | ms |\n|---|--:|\n| lint | 1200 |\n| test | 35 |\n\n\
                  - one\n  - nested\n- two\n\n1. first\n2. second\n\n\
                  ```rust\nfn main() {}\n```\n\n> quoted text\n\n---\n\nend";
    let markdown = rich::markdown::Markdown::new(source);
    let copied = CopyAs::Markdown.renderable(&console(), &markdown, 50);
    assert_eq!(
        copied,
        "# Report\n\nSee [the docs](https://example.com) for **more**.\n\n## Results\n\n\
         | check | ms |\n| --- | --- |\n| lint | 1200 |\n| test | 35 |\n\n\
         - one\n  - nested\n- two\n\n1. first\n2. second\n\n\
         ```text\nfn main() {}\n```\n\n> quoted text\n\n---\n\nend"
    );
    let html = CopyAs::Html.renderable(&console(), &markdown, 50);
    for part in [
        "<h1>Report</h1>",
        "<tr><td>lint</td><td>1200</td></tr>",
        "<ol>\n<li>first</li>",
        "<pre>fn main() {}</pre>",
        "<blockquote>\n<p>quoted text</p>\n</blockquote>",
    ] {
        assert!(html.contains(part), "{part} in {html}");
    }
}

#[test]
fn numbers_without_dots_need_a_run() {
    // One indented line starting with a number is prose.
    assert_eq!(
        CopyAs::Markdown.lines(&plain_lines(" 3 files changed")),
        "3 files changed"
    );
    assert_eq!(
        CopyAs::Markdown.lines(&plain_lines(" 1 a\n 2 b")),
        "1. a\n2. b"
    );
}

#[test]
fn a_code_block_keeps_lines_that_look_like_structure() {
    let code = |text: &str| vec![styled(text, "on black")];
    let lines = vec![
        code(" x = 1     "),
        code(" - item    "),
        code(" ---       "),
        code(" 1. first  "),
    ];
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "```text\nx = 1\n- item\n---\n1. first\n```"
    );
    assert_eq!(
        CopyAs::Html.lines(&lines),
        "<pre>x = 1\n- item\n---\n1. first</pre>"
    );
}

// Code blocks read back as code only when they are drawn with a background,
// which rich's Markdown gives them with `syntax`; without it they are plain
// text and nothing tells them from prose.
#[cfg(all(feature = "markdown", feature = "syntax"))]
#[test]
fn a_rendered_code_block_with_markers_stays_one_block() {
    let source = "```yaml\nname: x\n- item\n---\n```";
    let markdown = rich::markdown::Markdown::new(source);
    let copied = CopyAs::Markdown.renderable(&console(), &markdown, 40);
    assert_eq!(copied, "```text\nname: x\n- item\n---\n```");
}

#[test]
fn entity_like_text_is_escaped_in_markdown() {
    let lines = plain_lines("&copy; and &#65; but a & b");
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "\\&copy; and \\&#65; but a & b"
    );
}

#[test]
fn ordered_lists_keep_their_numbers_in_html() {
    let lines = plain_lines(" 5. fifth\n 6. sixth\n 9. ninth");
    assert_eq!(
        CopyAs::Markdown.lines(&lines),
        "5. fifth\n6. sixth\n9. ninth"
    );
    assert_eq!(
        CopyAs::Html.lines(&lines),
        "<ol start=\"5\">\n<li>fifth</li>\n<li>sixth</li>\n<li value=\"9\">ninth</li>\n</ol>"
    );
}
