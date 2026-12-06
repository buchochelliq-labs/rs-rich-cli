//! Select and MultiSelect, headless.

use rich_interact::headless::{self, Script};
use rich_interact::item::{Action, Item, Preview};
use rich_interact::{Fallback, Reason, ScriptedLineIo};
use rich_interact::{Key, MultiSelect, Outcome, PreviewLayout, Select, degrade};

/// The last view before the component collapsed to its answer.
fn before_answer(record: &headless::Record) -> &str {
    &record.frames[record.frames.len() - 2]
}

fn files() -> Vec<Item<&'static str>> {
    [
        "src/lib.rs",
        "src/main.rs",
        "docs/maintenance.md",
        "Cargo.toml",
        "README.md",
    ]
    .into_iter()
    .map(Item::from)
    .collect()
}

#[test]
fn arrows_and_enter_pick() {
    let (outcome, record) = headless::run(
        Select::new("Open", files()),
        Script::new().keys("down down enter"),
        60,
        12,
    );
    assert_eq!(outcome.unwrap(), Outcome::Done("docs/maintenance.md"));
    let first = &record.frames[0];
    assert!(
        first.starts_with("? Open › \n❯ src/lib.rs\n  src/main.rs"),
        "{first}"
    );
    assert!(
        first.contains("5/5 · ↑↓ move · enter pick · esc cancel"),
        "{first}"
    );
}

#[test]
fn typing_filters_and_ranks() {
    let (outcome, record) = headless::run(
        Select::new("Open", files()),
        Script::new().text("main").keys("enter"),
        60,
        12,
    );
    assert_eq!(outcome.unwrap(), Outcome::Done("src/main.rs"));
    let filtered = before_answer(&record);
    assert_eq!(record.last_frame(), "? Open › src/main.rs");
    assert!(
        filtered.starts_with("? Open › main\n❯ src/main.rs\n  docs/maintenance.md\n"),
        "{filtered}"
    );
    assert!(filtered.contains("2/5"), "{filtered}");
}

#[test]
fn highlights_matched_characters() {
    let (_, record) = headless::run(
        Select::new("Open", files()),
        Script::new().text("mr").keys("enter"),
        60,
        12,
    );
    let output = record.output();
    // The focused `src/main.rs`: `m` and `r` bold magenta inside bold.
    assert!(output.contains("\x1b[1;35mm\x1b[0m"), "{output:?}");
}

#[test]
fn nothing_matching_says_so_and_enter_waits() {
    let (outcome, record) = headless::run(
        Select::new("Open", files()),
        Script::new()
            .text("zzz")
            .keys("enter backspace backspace backspace enter"),
        60,
        12,
    );
    assert_eq!(outcome.unwrap(), Outcome::Done("src/lib.rs"));
    assert!(
        record
            .frames
            .iter()
            .any(|frame| frame.contains("  no matches"))
    );
}

#[test]
fn escape_cancels() {
    let (outcome, record) = headless::run(
        Select::new("Open", files()),
        Script::new().keys("escape"),
        60,
        12,
    );
    assert_eq!(outcome.unwrap(), Outcome::Cancelled);
    assert_eq!(record.last_frame(), "? Open › cancelled");
    // The collapsed answer leaves nothing of the list below it.
    assert!(
        record.output().ends_with("\r\n\x1b[J\x1b[?25h"),
        "{:?}",
        record.output()
    );
}

#[test]
fn scrolls_a_long_list() {
    let items: Vec<Item<usize>> = (1..=50).map(Item::from).collect();
    let script = Script::new().keys("pagedown pagedown down enter");
    let (outcome, record) = headless::run(Select::new("Number", items).height(5), script, 40, 12);
    assert_eq!(outcome.unwrap(), Outcome::Done(12));
    let last = before_answer(&record);
    assert!(last.contains("❯ 12"), "{last}");
    assert_eq!(
        last.lines().count(),
        7,
        "question, five rows, footer:\n{last}"
    );
}

#[test]
fn item_actions_pick_and_say_which() {
    let items = files()
        .into_iter()
        .map(|item| item.action(Action::new("edit", "Edit", Key::ctrl('e'))));
    let mut select = Select::new("Open", items);
    let (outcome, _) = headless::run(&mut select, Script::new().keys("down ctrl+e"), 60, 12);
    assert_eq!(outcome.unwrap(), Outcome::Done("src/main.rs"));
    assert_eq!(select.action(), Some("edit"));
}

#[test]
fn preview_beside_on_wide_terminals_and_below_on_narrow() {
    let items = vec![
        Item::new(1, "alpha").preview(Preview::Text("first\npreview".into())),
        Item::new(2, "beta").preview(Preview::Markup("[bold]second[/]".into())),
    ];
    let (_, record) = headless::run(
        Select::new("Pick", items.clone()),
        Script::new().keys("down enter"),
        80,
        12,
    );
    let wide = before_answer(&record);
    assert!(wide.contains("  alpha"), "{wide}");
    assert!(wide.contains(" │ second"), "{wide}");
    let (_, record) = headless::run(
        Select::new("Pick", items.clone()),
        Script::new().keys("enter"),
        50,
        12,
    );
    let narrow = before_answer(&record);
    let rule = narrow.find('─').expect("a rule above the preview");
    assert!(narrow[rule..].contains("first\npreview"), "{narrow}");
    let (_, record) = headless::run(
        Select::new("Pick", items).preview(PreviewLayout::Hidden),
        Script::new().keys("enter"),
        80,
        12,
    );
    assert!(!before_answer(&record).contains("preview"));
}

#[test]
fn multi_select_marks_with_tab() {
    let script = Script::new().keys("tab down tab enter");
    let (outcome, record) = headless::run(MultiSelect::new("Stage", files()), script, 60, 12);
    // Tab marks and moves down: src/lib.rs, then (down) docs/maintenance.md.
    assert_eq!(
        outcome.unwrap(),
        Outcome::Done(vec!["src/lib.rs", "docs/maintenance.md"])
    );
    assert_eq!(
        record.last_frame(),
        "? Stage › src/lib.rs, docs/maintenance.md"
    );
    let last = before_answer(&record);
    assert!(last.contains("◉ src/lib.rs"), "{last}");
    assert!(last.contains("2 marked"), "{last}");
}

#[test]
fn multi_select_without_marks_picks_the_focused_and_ctrl_a_marks_matches() {
    let (outcome, _) = headless::run(
        MultiSelect::new("Stage", files()),
        Script::new().keys("down enter"),
        60,
        12,
    );
    assert_eq!(outcome.unwrap(), Outcome::Done(vec!["src/main.rs"]));
    let (outcome, _) = headless::run(
        MultiSelect::new("Stage", files()),
        Script::new().text("md").keys("ctrl+a enter"),
        60,
        12,
    );
    let mut picked = outcome.unwrap().value().unwrap();
    picked.sort();
    assert_eq!(picked, ["README.md", "docs/maintenance.md"]);
}

#[test]
fn degrades_to_numbers_or_names() {
    let reason = Reason::StdinNotTerminal;
    let mut io = ScriptedLineIo::new(["2"]);
    let mut select = Select::new("Open", files());
    assert_eq!(
        degrade(&mut select, Fallback::Prompt, reason, &mut io).unwrap(),
        Outcome::Done("src/main.rs")
    );
    assert!(
        io.written
            .starts_with("Open\n  1) src/lib.rs\n  2) src/main.rs\n"),
        "{}",
        io.written
    );
    let mut io = ScriptedLineIo::new(["readme"]);
    assert_eq!(
        degrade(&mut select, Fallback::Prompt, reason, &mut io).unwrap(),
        Outcome::Done("README.md")
    );
    let mut io = ScriptedLineIo::new(["nothing-like-this"]);
    assert!(degrade(&mut select, Fallback::Prompt, reason, &mut io).is_err());
    let mut defaulted = Select::new("Open", files()).default(3);
    assert_eq!(
        degrade(&mut defaulted, Fallback::Default, reason, &mut io).unwrap(),
        Outcome::Done("Cargo.toml")
    );
    let mut multi = MultiSelect::new("Stage", files()).marked([0, 4]);
    assert_eq!(
        degrade(&mut multi, Fallback::Default, reason, &mut io).unwrap(),
        Outcome::Done(vec!["src/lib.rs", "README.md"])
    );
    let mut io = ScriptedLineIo::new(["1, cargo"]);
    assert_eq!(
        degrade(&mut multi, Fallback::Prompt, reason, &mut io).unwrap(),
        Outcome::Done(vec!["src/lib.rs", "Cargo.toml"])
    );
}

#[test]
fn at_the_end_of_input_or_on_an_empty_line_the_default_answers() {
    let reason = Reason::NoTerminal;
    let mut defaulted = Select::new("Open", files()).default(3);
    let mut io = ScriptedLineIo::new(Vec::<String>::new());
    assert_eq!(
        degrade(&mut defaulted, Fallback::Prompt, reason, &mut io).unwrap(),
        Outcome::Done("Cargo.toml")
    );
    let mut io = ScriptedLineIo::new([""]);
    assert_eq!(
        degrade(&mut defaulted, Fallback::Prompt, reason, &mut io).unwrap(),
        Outcome::Done("Cargo.toml")
    );
    let mut multi = MultiSelect::new("Stage", files()).marked([0, 4]);
    let mut io = ScriptedLineIo::new(Vec::<String>::new());
    assert_eq!(
        degrade(&mut multi, Fallback::Prompt, reason, &mut io).unwrap(),
        Outcome::Done(vec!["src/lib.rs", "README.md"])
    );
    // No default: no answer.
    for mut io in [
        ScriptedLineIo::new(Vec::<String>::new()),
        ScriptedLineIo::new([""]),
    ] {
        let result = degrade(
            &mut Select::new("Open", files()),
            Fallback::Prompt,
            reason,
            &mut io,
        );
        assert!(result.is_err(), "{result:?}");
    }
    let mut io = ScriptedLineIo::new(Vec::<String>::new());
    assert!(matches!(
        degrade(
            &mut MultiSelect::new("Stage", files()),
            Fallback::Prompt,
            reason,
            &mut io
        ),
        Err(rich_interact::Error::NotInteractive(
            rich_interact::NotInteractive::NoDefault(Reason::NoTerminal)
        ))
    ));
}

#[test]
fn a_pasted_query_drops_terminal_controls() {
    let script = Script::new()
        .event(rich_interact::Event::Paste("ma\x1b\x07\u{9b}in".into()))
        .keys("enter");
    let (outcome, record) = headless::run(Select::new("Open", files()), script, 60, 10);
    assert_eq!(outcome.unwrap(), Outcome::Done("src/main.rs"));
    assert!(!record.output().contains('\u{9b}'), "{:?}", record.output());
}

/// A parent index past the list is skipped, not indexed (0.0.14
/// release-test audit B3): `keep_ancestors` and `FilterState::set_tree`
/// take a caller's parent list as it is.
#[test]
fn keep_ancestors_skips_a_parent_past_the_list() {
    use rich_interact::kit::{FilterState, keep_ancestors};

    let (list, context) = keep_ancestors(vec![(1, vec![0])], &[None, Some(7)]);
    assert_eq!(list, [(1, vec![0])]);
    assert_eq!(context, [false]);

    let mut filter = FilterState::default();
    filter.set_tree(Some(vec![None, Some(7), Some(1)]));
    filter.set_candidates(["root", "lost", "leaf"]);
    filter.query_mut().push_str("leaf");
    filter.refilter();
    let indices: Vec<usize> = filter.matches().iter().map(|(index, _)| *index).collect();
    assert_eq!(indices, [1, 2]);
}

// ---- Truncation and show-more (#433) ----

#[test]
fn a_cut_row_ends_in_an_ellipsis_and_ctrl_e_shows_it_in_full() {
    let long = "a-very-long-file-name-that-does-not-fit-in-the-list-at-sixty-columns.rs";
    let items = vec![Item::from(long), Item::from("short.rs")];
    let select = || Select::new("Open", items.clone()).preview(PreviewLayout::Hidden);
    // Cut: the row ends in `…` and the footer offers the key.
    let (_, record) = headless::run(select(), Script::new().keys("escape"), 30, 8);
    let first = &record.frames[0];
    let row = first.lines().find(|line| line.contains("a-very")).unwrap();
    assert!(row.ends_with('…'), "{first}");
    assert_eq!(rich::cells::cell_len(row), 30);
    // The footer is cut too, at 30 columns: wide enough, it says ctrl+e.
    let (_, record) = headless::run(select(), Script::new().keys("escape"), 60, 8);
    assert!(
        record.frames[0].contains("ctrl+e more"),
        "{}",
        record.frames[0]
    );
    // Ctrl+E: the label folded under the list, in full.
    let (outcome, record) = headless::run(select(), Script::new().keys("ctrl+e enter"), 30, 10);
    assert_eq!(outcome.unwrap(), Outcome::Done(long));
    let open = before_answer(&record);
    let folded: String = open
        .lines()
        .filter_map(|line| line.strip_prefix("  │ "))
        .collect();
    assert_eq!(folded.trim_end(), long, "{open}");
    // A short row is not cut, and ctrl+e is not offered for it.
    let (_, record) = headless::run(select(), Script::new().keys("down escape"), 60, 8);
    let frame = before_answer(&record);
    assert!(!frame.contains("ctrl+e more"), "{frame}");
    // Ctrl+E again hides the block.
    let script = Script::new().keys("ctrl+e ctrl+e escape");
    let (_, record) = headless::run(select(), script, 60, 10);
    let frame = before_answer(&record);
    assert!(!frame.contains("  │ "), "{frame}");
}

#[test]
fn show_more_takes_rows_from_the_list_not_the_footer() {
    let long = "word ".repeat(80);
    let items: Vec<Item<String>> = (0..20)
        .map(|n| Item::new(n.to_string(), format!("{n} {long}")))
        .collect();
    let select = Select::new("Pick", items).preview(PreviewLayout::Hidden);
    let (_, record) = headless::run(select, Script::new().keys("ctrl+e escape"), 60, 12);
    let frame = before_answer(&record);
    assert_eq!(frame.lines().count(), 12, "{frame}");
    // Three rows of the list stay; the block's last line says what is
    // left out.
    let rows = frame.lines().filter(|line| line.ends_with('…')).count();
    assert_eq!(rows, 3, "{frame}");
    assert!(frame.contains("more lines"), "{frame}");
    assert!(
        frame.lines().last().unwrap().contains("ctrl+e less"),
        "{frame}"
    );
}

#[test]
fn show_more_keeps_the_focused_row_in_view() {
    // Down the list, then ctrl+e: the block takes rows from the list, and
    // the list scrolls so the focused row and its pointer stay on screen.
    let long = "word ".repeat(80);
    let items: Vec<Item<String>> = (0..20)
        .map(|n| Item::new(n.to_string(), format!("{n} {long}")))
        .collect();
    let select = Select::new("Pick", items).preview(PreviewLayout::Hidden);
    let script = Script::new().keys("down down down down down ctrl+e enter");
    let (outcome, record) = headless::run(select, script, 60, 12);
    assert_eq!(outcome.unwrap(), Outcome::Done("5".to_string()));
    let frame = before_answer(&record);
    assert!(
        frame.lines().any(|line| line.starts_with("❯ 5 word")),
        "{frame}"
    );
}
