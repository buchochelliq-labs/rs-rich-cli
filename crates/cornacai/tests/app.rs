//! Cornacai on intuiTUIve's driver, against rs-rich-acp's fake agent
//! replaying a transcript: no agent, no network, no terminal. Each test
//! also checks that the client sent what the transcript expects.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cornacai::__private::testing::{PROMPT_GUARD, finish_replay, replay_finished, wait_for};
use cornacai::{Handle, Launch, Options, app};
use rich_acp::replay::Transcript;
use rich_intuituive::Driver;

const WAIT: Duration = Duration::from_secs(10);

fn fixture(name: &str) -> Transcript {
    Transcript::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

/// A fresh workspace for one test.
fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cornacai-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn start(name: &str, dir: &Path) -> (Driver, Handle) {
    start_with(replay(name, dir))
}

fn replay(name: &str, dir: &Path) -> Options {
    Options::new(Launch::replay(fixture(name), Some(WAIT)), dir)
}

/// A session file beside the workspace `dir`, holding `sess_old`, an
/// earlier session of the replayed agent there, as
/// `docs/formats/cornacai-sessions.md` writes it.
fn store_with_old_session(dir: &Path) -> PathBuf {
    let state = dir.with_extension("state");
    let _ = std::fs::remove_dir_all(&state);
    std::fs::create_dir_all(&state).unwrap();
    let path = state.join("sessions.jsonl");
    let line = serde_json::json!({"schema": 1, "id": "sess_old", "agent": "replay",
        "cwd": dir, "title": "Greeting", "lastUsed": 1});
    std::fs::write(&path, format!("{line}\n")).unwrap();
    path
}

/// The sessions kept in the session file at `path`: (id, title, last
/// used), as a line holds them.
fn kept(path: &Path) -> Vec<(String, String, u64)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(v["schema"], 1, "{line}");
            (
                v["id"].as_str().unwrap().to_string(),
                v["title"].as_str().unwrap().to_string(),
                v["lastUsed"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn start_with(options: Options) -> (Driver, Handle) {
    let (app, handle) = app(options);
    (app.driver(100, 30), handle)
}

fn screen(driver: &Driver) -> String {
    driver.screen().plain().join("\n")
}

/// Waits for the transcript to have replayed whole.
fn finish(driver: &mut Driver, handle: &Handle) {
    let start = std::time::Instant::now();
    while !replay_finished(handle) && start.elapsed() < WAIT {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    finish_replay(handle).unwrap().unwrap();
}

/// Answers the prompt that just opened with `keys`, once it takes keys:
/// a prompt takes none for a moment after it opens.
fn answer(driver: &mut Driver, keys: &str) {
    driver.advance(PROMPT_GUARD);
    driver.press(keys);
}

/// Type `text` into the prompt and send it.
fn send(driver: &mut Driver, text: &str) {
    driver.type_text(text);
    driver.press("enter");
}

#[test]
fn a_reply_streams_in_as_markdown_with_its_plan_and_title() {
    let dir = workspace("stream");
    let (mut driver, handle) = start("stream.jsonl", &dir);
    wait_for(&mut driver, "replay-agent 0.1", WAIT);
    wait_for(&mut driver, "mode Ask", WAIT);
    send(&mut driver, "Explain the plan");
    wait_for(&mut driver, "Done", WAIT);
    let text = screen(&driver);
    assert!(text.contains("❯ Explain the plan"), "{text}");
    // Markdown, rendered: the heading's text and bold without their marks.
    assert!(text.contains("Steps"), "{text}");
    assert!(!text.contains("# Steps"), "{text}");
    assert!(text.contains("First read the code, then test."), "{text}");
    assert!(text.contains("fn main() {}"), "{text}");
    // The escape sequence in the agent's text is neutralised.
    assert!(text.contains("Done �[2Jhere."), "{text}");
    // The thought is folded, its last line as its summary.
    assert!(text.contains("▸ Thinking"), "{text}");
    assert!(text.contains("The user wants a short plan."), "{text}");
    // The plan, and the title the agent gave the session.
    // A plan whose turn has ended is one line; F6 opens its steps.
    assert!(text.contains("Plan 1/2 · Run the tests"), "{text}");
    driver.press("f6");
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("✓ Read the code"), "{text}");
    assert!(text.contains("▸ Run the tests"), "{text}");
    // It is intuiTUIve's steps checklist: a screen reader hears each
    // step with its state.
    let read: Vec<String> = driver
        .accessibility()
        .iter()
        .map(|n| n.describe())
        .collect();
    assert!(
        read.iter()
            .any(|d| d.contains("Read the code done") && d.contains("Run the tests current")),
        "{read:?}"
    );
    wait_for(&mut driver, "1 Planning", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn a_permission_prompt_offers_the_agents_options_and_sends_the_choice() {
    let dir = workspace("permission");
    let (mut driver, handle) = start("permission.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Fix the config");
    wait_for(&mut driver, "The agent wants to edit a file", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("“Editing config.json” (the agent's words)"),
        "{text}"
    );
    assert!(text.contains("file config.json:3"), "{text}");
    // The options as a list, each with its key; no row of buttons.
    assert!(text.contains("y  Allow once"), "{text}");
    assert!(text.contains("a  Always allow edits"), "{text}");
    assert!(text.contains("n  Reject"), "{text}");
    assert_eq!(text.matches("Allow once").count(), 1, "{text}");
    // Its place in the list still answers.
    answer(&mut driver, "2");
    wait_for(&mut driver, "The config is fixed.", WAIT);
    let text = screen(&driver);
    assert!(!text.contains("The agent wants to edit"), "{text}");
    // The tool call's card: done, its output's last line as the summary.
    assert!(text.contains("▸ Edit config.json"), "{text}");
    assert!(text.contains("✓"), "{text}");
    assert!(text.contains("1 line ✓"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn a_permission_prompt_says_what_will_happen_why_and_what_each_option_means() {
    let dir = workspace("permission-why");
    let (mut driver, handle) = start("permission_why.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Is the fix right?");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    let text = screen(&driver);
    // What will happen leads: where it runs, then the command, once.
    assert!(text.contains("In the workspace"), "{text}");
    assert_eq!(text.matches("$ cargo test --all").count(), 1, "{text}");
    // Why: the agent's last paragraph before the call, as its words.
    assert!(text.contains("Why, in the agent's words:"), "{text}");
    assert!(
        text.contains("│ I will run the whole test suite, to see"),
        "{text}"
    );
    assert!(text.contains("│ The parser looked fine."), "{text}");
    assert!(!text.contains("│ First I read the parser."), "{text}");
    // What each option means.
    assert!(
        text.contains("this once; it asks again next time"),
        "{text}"
    );
    assert!(text.contains("without asking from now on"), "{text}");
    assert!(text.contains("may try another way"), "{text}");
    // The keys are said once, when the prompt takes them.
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    assert_eq!(text.matches("confirm").count(), 1, "{text}");
    answer(&mut driver, "y");
    send(&mut driver, "Read the docs");
    // No message before the call: its input's description stands in.
    wait_for(&mut driver, "Fetch https://example.com/guide", WAIT);
    let text = screen(&driver);
    assert!(text.contains("│ The guide names the setting"), "{text}");
    answer(&mut driver, "escape");
    wait_for(&mut driver, "I will not fetch it.", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn a_change_in_a_permission_prompt_is_shown_as_a_diff_to_accept_or_reject() {
    let dir = workspace("permission-diff");
    // b.txt is as the agent says; c.txt is not; d.txt is not there.
    std::fs::write(dir.join("b.txt"), "alpha\nbeta\n").unwrap();
    std::fs::write(dir.join("c.txt"), "changed meanwhile\n").unwrap();
    let (mut driver, handle) = start("permission_diff.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Tidy the files");
    // The diff, its size in words, and the actions by name, once it takes
    // keys.
    wait_for(&mut driver, "The agent wants to change a file", WAIT);
    assert!(screen(&driver).contains("Keys in a moment"));
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    assert!(
        text.contains("Edit b.txt: 2 lines added, 1 removed"),
        "{text}"
    );
    assert!(text.contains("+ BETA"), "{text}");
    assert!(text.contains("+ gamma"), "{text}");
    assert!(text.contains("- beta"), "{text}");
    assert!(text.contains("tab the diff"), "{text}");
    assert!(text.contains("accept this change; it asks again"), "{text}");
    // The same keys as every prompt: `y` accepts it once.
    driver.press("y");
    wait_for(&mut driver, "Edit c.txt", WAIT);
    // The diff is against the file as it is, and says it is not what the
    // agent showed.
    wait_for(
        &mut driver,
        "The file on disk differs from what the agent shows",
        WAIT,
    );
    assert!(screen(&driver).contains("- changed meanwhile"));
    answer(&mut driver, "n");
    wait_for(&mut driver, "Edit d.txt", WAIT);
    assert!(screen(&driver).contains("a change to a file that is not on disk"));
    answer(&mut driver, "2");
    wait_for(&mut driver, "Done tidying.", WAIT);
    let text = screen(&driver);
    // Changes applied without a prompt say why: the mode, or the
    // "always" chosen.
    assert!(
        text.contains("+1 −1 · applied without asking, in Accept edi"),
        "{text}"
    );
    assert!(
        text.contains("+1 −1 · applied without asking: you chose"),
        "{text}"
    );
    // Those asked about say nothing of the kind.
    for asked in ["b.txt", "c.txt", "d.txt"] {
        let line = text
            .lines()
            .find(|l| l.contains(&format!("Edit {asked}")))
            .unwrap_or_else(|| panic!("{asked}: {text}"));
        assert!(!line.contains("applied"), "{asked}: {text}");
    }
    finish(&mut driver, &handle);
}

#[test]
fn modes_show_by_name_and_change_with_shift_tab_or_the_picker() {
    let dir = workspace("modes");
    let (mut driver, handle) = start("modes.jsonl", &dir);
    // The mode by name, its keys, and plan mode named in the hints.
    wait_for(&mut driver, "mode Manual", WAIT);
    let text = screen(&driver);
    // The mode is in the status bar; the hints row names its key once.
    assert_eq!(text.matches("Shift+Tab").count(), 1, "{text}");
    assert!(text.contains("Shift+Tab mode"), "{text}");
    assert!(!text.contains("Alt+M"), "{text}");
    // Shift+Tab steps into plan mode, not into a mode never picked; the
    // agent refuses: a notice, and the mode stays.
    driver.press("shift+tab");
    wait_for(&mut driver, "The mode did not change to Plan", WAIT);
    assert!(screen(&driver).contains("Plan mode is busy"));
    assert!(screen(&driver).contains("mode Manual"));
    // Alt+M: the modes with what each does; the one picked is asked for.
    driver.press("alt+m");
    wait_for(&mut driver, "Create a plan before making changes", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("● Manual · Always ask before making changes"),
        "{text}"
    );
    assert!(
        text.contains("Bypass permissions · Skip every permission prompt"),
        "{text}"
    );
    driver.press("down enter");
    wait_for(&mut driver, "mode Accept edits", WAIT);
    assert!(screen(&driver).contains("Now in Accept edits mode."));
    // A mode other than the first and plan mode shows as a warning.
    let styled = rich_intuituive::testing::styled(&driver);
    assert!(styled.contains("[yellow] Accept edits [/]"), "{styled}");
    // Picked once, it is in Shift+Tab's round: the next is plan mode.
    driver.press("shift+tab");
    wait_for(&mut driver, "mode Plan", WAIT);
    // Leaving plan mode: the plan, readable, in the prompt.
    send(&mut driver, "Plan the fix");
    wait_for(
        &mut driver,
        "Switch out of Plan mode and start on this plan",
        WAIT,
    );
    let text = screen(&driver);
    assert!(text.contains("The plan (the agent's words)"), "{text}");
    assert!(text.contains("Steps"), "{text}");
    assert!(!text.contains("## Steps"), "{text}");
    assert!(text.contains("Fix the off-by-one"), "{text}");
    assert!(text.contains("│ I have read enough to plan it."), "{text}");
    answer(&mut driver, "2");
    wait_for(&mut driver, "Starting on step one.", WAIT);
    wait_for(&mut driver, "mode Manual", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn an_edit_is_reviewed_as_a_diff_then_written_or_refused() {
    let dir = workspace("edit");
    std::fs::write(dir.join("hello.txt"), "hello\nworld\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "mine\n").unwrap();
    let options = Options::new(Launch::replay(fixture("edit.jsonl"), Some(WAIT)), &dir)
        .read_files(false)
        .terminals(false);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Change the greeting");
    wait_for(&mut driver, "Review the edit", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("The agent wants to change hello.txt"),
        "{text}"
    );
    assert!(text.contains("world"), "{text}");
    assert!(text.contains("there"), "{text}");
    // Accept every hunk: nothing is written until `y`.
    answer(&mut driver, "A");
    driver.settle();
    assert_eq!(
        std::fs::read_to_string(dir.join("hello.txt")).unwrap(),
        "hello\nworld\n"
    );
    driver.press("y");
    // The second write is refused whole, and the file is left alone.
    wait_for(&mut driver, "The agent wants to change notes.txt", WAIT);
    assert_eq!(
        std::fs::read_to_string(dir.join("hello.txt")).unwrap(),
        "hello\nthere\n"
    );
    answer(&mut driver, "escape");
    wait_for(&mut driver, "One edit made.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("Wrote hello.txt"), "{text}");
    assert!(text.contains("Rejected the write to notes.txt"), "{text}");
    // The tool call's card, closed: its diff's file as its summary.
    assert!(text.contains("▸ Edit hello.txt"), "{text}");
    assert!(text.contains("+1 −1"), "{text}");
    assert!(!text.contains("failed"), "{text}");
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "mine\n"
    );
    finish(&mut driver, &handle);
}

#[test]
fn a_hunk_by_hunk_review_writes_only_what_was_accepted() {
    let dir = workspace("hunks");
    let old: String = (1..=12).map(|i| format!("line {i}\n")).collect();
    let new = old
        .replace("line 2\n", "line two\n")
        .replace("line 11\n", "line eleven\n");
    std::fs::write(dir.join("list.txt"), &old).unwrap();
    let transcript = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        r#"{"client": {"method": "initialize"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
        r#"{"client": {"method": "session/new"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#,
        r#"{"client": {"method": "session/prompt"}}"#,
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
            "params": {"sessionId": "s", "path": "$WORKSPACE/list.txt", "content": new}}}),
        r#"{"client": {"id": 9, "result": {}}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#,
    );
    let (mut driver, handle) = start_with(Options::new(
        Launch::replay(Transcript::parse(&transcript).unwrap(), Some(WAIT)),
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Number the list");
    wait_for(&mut driver, "Review the edit", WAIT);
    // The first hunk is under the cursor as the review opens: accept
    // it, reject the second, then write.
    answer(&mut driver, "a ] r y");
    wait_for(&mut driver, "1 of 2 hunks", WAIT);
    assert_eq!(
        std::fs::read_to_string(dir.join("list.txt")).unwrap(),
        old.replace("line 2\n", "line two\n")
    );
    finish(&mut driver, &handle);
}

/// A file changed by someone else while its edit was reviewed is not
/// overwritten: the review was made against other text.
#[test]
fn a_file_changed_during_its_review_is_not_overwritten() {
    let dir = workspace("changed");
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    let transcript = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        r#"{"client": {"method": "initialize"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
        r#"{"client": {"method": "session/new"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#,
        r#"{"client": {"method": "session/prompt"}}"#,
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
            "params": {"sessionId": "s", "path": "$WORKSPACE/a.txt", "content": "ONE\n"}}}),
        r#"{"client": {"id": 9, "error": {"code": -32603}}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#,
    );
    let (mut driver, handle) = start_with(Options::new(
        Launch::replay(Transcript::parse(&transcript).unwrap(), Some(WAIT)),
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Shout");
    wait_for(&mut driver, "Review the edit", WAIT);
    // The user edits the file elsewhere, then accepts the agent's edit.
    std::fs::write(dir.join("a.txt"), "one, edited\n").unwrap();
    answer(&mut driver, "A y");
    wait_for(&mut driver, "changed while the edit was reviewed", WAIT);
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).unwrap(),
        "one, edited\n"
    );
    finish(&mut driver, &handle);
}

/// A command prompt shows every variable the agent sets, and says when
/// one changes which program runs.
#[test]
fn a_command_prompt_shows_its_environment() {
    let dir = workspace("command-env");
    let transcript = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        r#"{"client": {"method": "initialize"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
        r#"{"client": {"method": "session/new"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#,
        r#"{"client": {"method": "session/prompt"}}"#,
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "terminal/create",
            "params": {"sessionId": "s", "command": "git", "args": ["status"],
                "env": [{"name": "PATH", "value": "/tmp/bin"}]}}}),
        r#"{"client": {"id": 9, "error": {"code": -32800}}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#,
    );
    let (mut driver, handle) = start_with(Options::new(
        Launch::replay(Transcript::parse(&transcript).unwrap(), Some(WAIT)),
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Status");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    let text = screen(&driver);
    assert!(text.contains("$ PATH=/tmp/bin git status"), "{text}");
    assert!(text.contains("change which program runs"), "{text}");
    answer(&mut driver, "n");
    finish(&mut driver, &handle);
}

/// Writing before any hunk is decided writes nothing: no hunk was
/// accepted, so the write is refused and the file is left alone.
#[test]
fn writing_with_nothing_accepted_asks_before_it_refuses() {
    let dir = workspace("undecided");
    let old = "one\ntwo\n";
    std::fs::write(dir.join("a.txt"), old).unwrap();
    let transcript = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        r#"{"client": {"method": "initialize"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
        r#"{"client": {"method": "session/new"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#,
        r#"{"client": {"method": "session/prompt"}}"#,
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
            "params": {"sessionId": "s", "path": "$WORKSPACE/a.txt", "content": "one\nTWO\n"}}}),
        r#"{"client": {"id": 9, "error": {"code": -32800}}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#,
    );
    let (mut driver, handle) = start_with(Options::new(
        Launch::replay(Transcript::parse(&transcript).unwrap(), Some(WAIT)),
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Shout the second line");
    wait_for(&mut driver, "Review the edit", WAIT);
    // The review says what `y` would do before it is pressed.
    assert!(screen(&driver).contains("Nothing accepted yet"));
    answer(&mut driver, "y");
    // Asked, not refused without a word; going back has the focus.
    wait_for(&mut driver, "Nothing is accepted yet", WAIT);
    answer(&mut driver, "enter");
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("Review the edit"), "{text}");
    assert!(!text.contains("Nothing is accepted yet"), "{text}");
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), old);
    // The review, uncovered, waits a moment again before it takes keys.
    answer(&mut driver, "y");
    wait_for(&mut driver, "Nothing is accepted yet", WAIT);
    answer(&mut driver, "n");
    wait_for(&mut driver, "Rejected the write to a.txt", WAIT);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), old);
    finish(&mut driver, &handle);
}

#[test]
fn an_at_mention_completes_and_goes_as_a_resource_link() {
    let dir = workspace("mention");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
    let (mut driver, handle) = start("mention.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.type_text("Read @src/ma");
    wait_for(&mut driver, "src/main.rs", WAIT);
    // Enter takes the candidate, then the rest of the prompt follows.
    driver.press("enter");
    driver.type_text("please");
    driver.press("enter");
    wait_for(&mut driver, "It prints nothing.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("❯ Read @src/main.rs please"), "{text}");
    assert!(text.contains("with @src/main.rs"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn sessions_are_tabs_each_with_its_own_conversation() {
    let dir = workspace("sessions");
    let (mut driver, handle) = start("sessions.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+n");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Second");
    wait_for(&mut driver, "Answer from two.", WAIT);
    // Back to the first session: its own, empty conversation.
    driver.press("alt+p");
    driver.settle();
    let text = screen(&driver);
    assert!(!text.contains("Answer from two."), "{text}");
    send(&mut driver, "First");
    wait_for(&mut driver, "Answer from one.", WAIT);
    assert!(!screen(&driver).contains("Answer from two."));
    driver.press("alt+2");
    wait_for(&mut driver, "Answer from two.", WAIT);
    assert!(!screen(&driver).contains("Answer from one."));
    finish(&mut driver, &handle);
}

#[test]
fn the_shell_pane_opens_beside_the_conversation_and_is_the_users_own() {
    let dir = workspace("shell");
    let host = rich_embed::ReplayHost::new().output("user@box:~$ ");
    let shell = host.handle();
    let transcript = Transcript::parse(
        r#"{"client": {"method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
{"client": {"method": "session/new"}}
{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}
{"quiet": 300}"#,
    )
    .unwrap();
    let options = Options::new(Launch::replay(transcript, Some(WAIT)), &dir)
        .shell_pane(move || rich_embed::terminal_with(host));
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    assert!(!screen(&driver).contains("user@box"));
    driver.press("ctrl+t");
    wait_for(&mut driver, "user@box:~$", WAIT);
    // Keys typed there go to the shell, not to the agent (the transcript
    // expects nothing more from the client).
    driver.type_text("ls");
    driver.settle();
    assert_eq!(shell.written(), b"ls");
    driver.press("ctrl+t");
    driver.settle();
    assert!(!screen(&driver).contains("user@box"));
    driver.type_text("x");
    driver.settle();
    assert_eq!(shell.written(), b"ls");
    finish(&mut driver, &handle);
}

/// The shell pane starts in the workspace, not where Cornacai was run.
#[cfg(unix)]
#[test]
fn the_shell_pane_starts_in_the_workspace() {
    let dir = workspace("shell-cwd");
    assert_ne!(std::env::current_dir().unwrap(), dir);
    let transcript = Transcript::parse(
        r#"{"client": {"method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
{"client": {"method": "session/new"}}
{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}
{"quiet": 300}"#,
    )
    .unwrap();
    let options = Options::new(Launch::replay(transcript, Some(WAIT)), &dir).shell_command(vec![
        "sh".into(),
        "-c".into(),
        format!(
            "[ \"$(pwd -P)\" = '{}' ] && echo in-the-workspace || echo elsewhere; sleep 5",
            dir.display()
        ),
    ]);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+t");
    wait_for(&mut driver, "in-the-workspace", WAIT);
    driver.press("ctrl+t");
    finish(&mut driver, &handle);
}

#[test]
fn a_command_is_asked_about_then_runs_and_its_output_shows_in_its_card() {
    let dir = workspace("terminal");
    let (mut driver, handle) = start("terminal.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Run the tests");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    assert!(screen(&driver).contains("$ echo tests passed"));
    answer(&mut driver, "y");
    // The second command is refused.
    wait_for(&mut driver, "$ rm -rf build", WAIT);
    answer(&mut driver, "escape");
    finish(&mut driver, &handle);
    driver.settle();
    // Open the card: the command and its output.
    let text = screen(&driver);
    assert!(text.contains("▸ Run echo tests passed"), "{text}");
    assert!(text.contains("Refused the command rm -rf build"), "{text}");
    assert!(driver.click_text("Run echo tests passed"));
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("▾ Run echo tests passed"), "{text}");
    assert!(text.contains("tests passed"), "{text}");
}

/// The docs tape's transcript (`docs/tapes/fixtures/cornacai/demo.jsonl`),
/// driven as the tape drives it, so the tape cannot drift from the app.
#[test]
fn the_docs_tape_replays() {
    let dir = workspace("tape");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/main.rs"),
        "fn main() {\n    println!(\"Hello\");\n}\n",
    )
    .unwrap();
    let transcript = Transcript::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/tapes/fixtures/cornacai/demo.jsonl"),
    )
    .unwrap();
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "demo-agent 1.0", WAIT);
    wait_for(&mut driver, "mode Ask", WAIT);
    driver.type_text("Greet by name in @src/ma");
    wait_for(&mut driver, "src/main.rs", WAIT);
    driver.press("enter");
    driver.type_text("please");
    driver.press("enter");
    wait_for(&mut driver, "Review the edit", WAIT);
    answer(&mut driver, "A y");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    assert!(screen(&driver).contains("$ cargo test"));
    assert!(screen(&driver).contains("│ Now the tests, to check both greetings."));
    answer(&mut driver, "y");
    wait_for(&mut driver, "and the tests pass.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1 Greeting by name"), "{text}");
    assert!(text.contains("Plan ✓ 3/3 done"), "{text}");
    assert!(text.contains("▸ Run cargo test"), "{text}");
    assert!(
        std::fs::read_to_string(dir.join("src/main.rs"))
            .unwrap()
            .contains("Hello, {name}!")
    );
    finish(&mut driver, &handle);
}

#[test]
fn a_session_is_reopened_with_its_history_replayed_then_goes_on() {
    let dir = workspace("resume");
    let store = store_with_old_session(&dir);
    let options = replay("resume.jsonl", &dir)
        .session_file(&store)
        .resume("sess_old");
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Reopened", WAIT);
    let text = screen(&driver);
    // The tab keeps the stored title; the replayed history fills it.
    assert!(text.contains("1 Greeting"), "{text}");
    assert!(text.contains("❯ What does main do?"), "{text}");
    assert!(text.contains("It prints a greeting."), "{text}");
    assert!(text.contains("▸ Read main.rs"), "{text}");
    assert!(text.contains("mode Code"), "{text}");
    send(&mut driver, "And now?");
    wait_for(&mut driver, "Now it greets by name.", WAIT);
    finish(&mut driver, &handle);
    // Used again: the store says so, its title kept.
    let (_, title, last_used) = kept(&store)
        .into_iter()
        .find(|(id, ..)| id == "sess_old")
        .unwrap();
    assert!(last_used > 1);
    assert_eq!(title, "Greeting");
}

#[test]
fn ctrl_o_lists_the_stored_sessions_and_reopens_one_in_a_tab() {
    let dir = workspace("reopen");
    let store = store_with_old_session(&dir);
    let (mut driver, handle) = start_with(replay("reopen.jsonl", &dir).session_file(&store));
    wait_for(&mut driver, "1 Fresh work", WAIT);
    // The new session is kept too, for next time, with the agent's title.
    let fresh = kept(&store).into_iter().find(|(id, ..)| id == "sess_new");
    assert_eq!(fresh.unwrap().1, "Fresh work");
    driver.press("ctrl+o");
    wait_for(&mut driver, "Reopen a session", WAIT);
    let text = screen(&driver);
    assert!(text.contains("Greeting"), "{text}");
    assert!(text.contains("sess_old"), "{text}");
    // The newest first: sess_new, then sess_old.
    driver.press("down enter");
    wait_for(&mut driver, "Earlier answer.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("2 Greeting"), "{text}");
    assert!(text.contains("❯ Earlier question"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn resuming_with_an_agent_that_cannot_load_opens_a_new_session() {
    let dir = workspace("no-load");
    let store = store_with_old_session(&dir);
    let options = replay("no_load.jsonl", &dir)
        .session_file(&store)
        .resume("sess_old");
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "cannot reopen a session", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    // Ctrl+O still lists the sessions: one the agent cannot replay is
    // shown from Cornacai's own record, when it kept one.
    driver.press("ctrl+o");
    wait_for(&mut driver, "Reopen a session", WAIT);
    driver.press("escape");
    finish(&mut driver, &handle);
}

#[test]
fn signing_in_with_the_agents_method_then_the_failed_step_runs_again() {
    let dir = workspace("signin");
    let (mut driver, handle) = start("signin.jsonl", &dir);
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1  Log in with the browser"), "{text}");
    assert!(text.contains("Opens a page to sign in"), "{text}");
    assert!(text.contains("2  Use an API key"), "{text}");
    assert!(text.contains("n  Not now"), "{text}");
    // A terminal sign-in is not offered when there is no command to run it
    // with (a replay has none).
    assert!(!text.contains("Log in from a terminal"), "{text}");
    answer(&mut driver, "2");
    wait_for(&mut driver, "Signed in with Use an API key.", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    // The prompt fails for want of a sign-in: signing in sends it again.
    send(&mut driver, "Hello");
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    answer(&mut driver, "1");
    wait_for(&mut driver, "Hello, signed-in user.", WAIT);
    let text = screen(&driver);
    assert_eq!(text.matches("❯ Hello").count(), 1, "{text}");
    assert!(!text.contains("failed"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn closing_the_sign_in_prompt_signs_in_with_nothing() {
    let dir = workspace("signin-refused");
    let (mut driver, handle) = start("signin_refused.jsonl", &dir);
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    answer(&mut driver, "escape");
    wait_for(&mut driver, "Not signed in", WAIT);
    assert!(screen(&driver).contains("waiting for the agent"));
    finish(&mut driver, &handle);
}

#[test]
fn a_terminal_sign_in_runs_the_agents_command_in_the_terminal_then_retries() {
    let dir = workspace("signin-terminal");
    let options = replay("signin_terminal.jsonl", &dir)
        .sign_in_command(Some(vec!["claude-agent-acp".into()]));
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1  Claude Subscription"), "{text}");
    assert!(text.contains("2  Anthropic Console"), "{text}");
    assert!(text.contains("in this terminal"), "{text}");
    // The exact command, before the terminal is handed over.
    assert!(
        text.contains("runs $ claude-agent-acp --cli auth login --claudeai"),
        "{text}"
    );
    answer(&mut driver, "1");
    // The terminal goes to the agent's own command with the method's
    // arguments; authenticate is not called.
    let start = std::time::Instant::now();
    let handoff = loop {
        driver.settle();
        if let Some(handoff) = driver.take_handoff() {
            break handoff;
        }
        assert!(start.elapsed() < WAIT, "no handoff: {}", screen(&driver));
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let program = handoff.command.get_program().to_string_lossy().into_owned();
    assert!(program.contains("claude-agent-acp"), "{program}");
    let args: Vec<String> = handoff
        .command
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args, ["--cli", "auth", "login", "--claudeai"]);
    driver.handed_back(handoff, Ok(Some(0)));
    wait_for(&mut driver, "Signed in with Claude Subscription.", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn an_agent_offering_no_sign_in_is_explained() {
    let dir = workspace("signin-none");
    let (mut driver, handle) = start("signin_none.jsonl", &dir);
    wait_for(&mut driver, "needs you to sign in first", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("offers no way to sign in from here"),
        "{text}"
    );
    assert!(text.contains("Ctrl+N"), "{text}");
    assert!(!text.contains("The agent asks you to sign in"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn claudes_adapter_offering_no_sign_in_is_given_the_command_to_paste() {
    // As claude-agent-acp does for a client without `auth.terminal`.
    let dir = workspace("signin-none-claude");
    let options =
        replay("signin_none.jsonl", &dir).sign_in_command(Some(vec!["claude-agent-acp".into()]));
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "needs you to sign in first", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("claude-agent-acp --cli auth login --claudeai"),
        "{text}"
    );
    assert!(text.contains("press Ctrl+N"), "{text}");
    finish(&mut driver, &handle);
}

#[cfg(unix)]
#[test]
fn with_the_pty_setting_a_command_runs_on_a_terminal() {
    let dir = workspace("pty");
    let (mut driver, handle) = start_with(replay("terminal_pty.jsonl", &dir).pty(true));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Check");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    answer(&mut driver, "y");
    finish(&mut driver, &handle);
    driver.settle();
    assert!(driver.click_text("▸ Run"));
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("on a terminal"), "{text}");
    assert!(!text.contains("on pipes"), "{text}");
}

#[test]
fn the_tab_line_and_hints_row_are_intuituives_tabs_and_key_hints() {
    let dir = workspace("tabline");
    let (app, handle) = app(replay("sessions.jsonl", &dir));
    // A user's keymap moves a binding: the hints row follows it.
    let mut driver = app.keymap([("session.new", "ctrl+g")]).driver(110, 30);
    wait_for(&mut driver, "Prompt", WAIT);
    let rows = |driver: &Driver| -> Vec<String> {
        rich_intuituive::testing::styled(driver)
            .lines()
            .map(String::from)
            .collect()
    };
    let shown = rows(&driver);
    assert!(
        shown[0].starts_with("[bold underline] 1 Session 1   [/]"),
        "{}",
        shown[0]
    );
    // Help and quit keep their place whatever the width; the keymap's key
    // shows.
    let hints = screen(&driver);
    let hints = hints.lines().last().unwrap().trim_end().to_string();
    assert_eq!(
        hints,
        "Enter send · Alt+Enter new line · F1 help · Ctrl+Q quit · Ctrl+T shell · \
         Ctrl+G new session · Alt+N/P tab",
        "{}",
        screen(&driver)
    );
    driver.press("ctrl+g");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    assert!(
        rows(&driver)[0].starts_with(" 1 Session 1   [bold underline] 2 Session 2   [/]"),
        "{}",
        rows(&driver)[0]
    );
    send(&mut driver, "Second");
    wait_for(&mut driver, "Answer from two.", WAIT);
    // A click on the first tab selects it, and the prompt keeps the keys.
    assert!(driver.click_text("1 Session 1"));
    driver.settle();
    assert!(!screen(&driver).contains("Answer from two."));
    assert!(rows(&driver)[0].starts_with("[bold underline] 1 Session 1   [/]"));
    send(&mut driver, "First");
    wait_for(&mut driver, "Answer from one.", WAIT);
    finish(&mut driver, &handle);
}

// Cancellation, disconnection and recovery (#869).

#[test]
fn a_cancelled_turn_ends_when_the_agent_says_so() {
    let dir = workspace("cancel");
    let (mut driver, handle) = start("cancel.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Take your time");
    wait_for(&mut driver, "Working on it", WAIT);
    driver.press("escape");
    wait_for(&mut driver, "The turn was cancelled.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("Cancelling…"), "{text}");
    assert!(text.contains("╭─ Prompt"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn a_cancel_that_cannot_be_sent_says_so_and_the_turn_goes_on() {
    let dir = workspace("cancel-unsent");
    let (mut driver, handle) = start("cancel_unsent.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "Working on it", WAIT);
    driver.press("escape");
    wait_for(&mut driver, "The cancel was not sent:", WAIT);
    let text = screen(&driver);
    assert!(text.contains("the agent is working"), "{text}");
    assert!(!text.contains("Cancelling…"), "{text}");
    // The agent ends the turn itself.
    wait_for(&mut driver, "and done.", WAIT);
    wait_for(&mut driver, "╭─ Prompt", WAIT);
    finish(&mut driver, &handle);
}

/// Esc while the agent has stopped reading: the cancel waits to be written,
/// and the app does not wait for it.
#[cfg(unix)]
#[test]
fn a_cancel_an_agent_does_not_read_does_not_hold_the_app() {
    let dir = workspace("deaf");
    std::fs::write(dir.join("big"), "x".repeat(1 << 20)).unwrap();
    let says = |v: serde_json::Value| format!("read l; echo '{v}'; ");
    let script = [
        says(serde_json::json!({"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}})),
        says(serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}})),
        // It asks for more than its input holds, and reads no more.
        says(
            serde_json::json!({"jsonrpc": "2.0", "id": 9, "method": "fs/read_text_file",
            "params": {"sessionId": "s", "path": dir.join("big")}}),
        ),
        "exec sleep 30".to_string(),
    ]
    .concat();
    let (mut driver, _handle) =
        start_with(Options::new(Launch::command(["sh", "-c", &script]), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "big (1.0 MiB)", WAIT);
    // The answer fills the pipe a moment after it is noted.
    std::thread::sleep(Duration::from_millis(300));
    let pressed = std::time::Instant::now();
    driver.press("esc");
    assert!(pressed.elapsed() < Duration::from_secs(10));
    wait_for(&mut driver, "Cancelling", WAIT);
}

#[test]
fn an_ignored_cancel_stalls_without_a_second_prompt_and_a_restart_recovers() {
    let dir = workspace("cancel-ignored");
    let options = replay("cancel_ignored.jsonl", &dir)
        .cancel_grace(Duration::from_millis(500))
        .then_replay(fixture("restart_load.jsonl"));
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Do it");
    wait_for(&mut driver, "Working on it", WAIT);
    driver.press("escape");
    wait_for(&mut driver, "cancelling…", WAIT);
    // The grace passes: the tab says so, and the turn stays open.
    driver.advance(Duration::from_secs(1));
    wait_for(&mut driver, "The agent has not stopped", WAIT);
    let text = screen(&driver);
    assert!(text.contains("the agent has not stopped"), "{text}");
    assert!(text.contains("Ctrl+R restarts the agent"), "{text}");
    // No second prompt starts: what is sent now waits in the queue (the
    // transcript's quiet step would fail on a prompt).
    send(&mut driver, "And now?");
    wait_for(&mut driver, "1. And now?", WAIT);
    // Restarting asks first, and says what it affects.
    driver.press("ctrl+r");
    wait_for(&mut driver, "Restart the agent?", WAIT);
    let text = screen(&driver);
    assert!(text.contains("this tab uses it"), "{text}");
    assert!(text.contains("(cancelling: interrupted)"), "{text}");
    assert!(text.contains("Each tab's session is"), "{text}");
    // The same prompt as every question: keeping it running has the focus.
    let bar = text.lines().find(|l| l.contains("▌")).unwrap_or("");
    assert!(bar.contains("n  Keep it running"), "{text}");
    answer(&mut driver, "y");
    wait_for(&mut driver, "Reconnected:", WAIT);
    wait_for(&mut driver, "stubborn 2", WAIT);
    let text = screen(&driver);
    // The conversation stays; the agent's replay of it is not shown again,
    // nor what the old agent sent after it was replaced.
    assert!(text.contains("Working on it"), "{text}");
    assert!(
        text.contains("The agent was restarted during this turn"),
        "{text}"
    );
    assert!(!text.contains("REPLAYED history"), "{text}");
    assert!(!text.contains("LATE from the old agent"), "{text}");
    assert!(!text.contains("before the cancel took effect"), "{text}");
    // What was queued through it all waits for the user (the restart
    // paused the queue), then goes to the reopened session.
    assert!(text.contains("Queued, paused"), "{text}");
    driver.press("alt+q");
    wait_for(&mut driver, "Fresh answer.", WAIT);
    wait_for(&mut driver, "╭─ Prompt", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn a_disconnection_reaches_every_tab_and_keeps_drafts_and_transcripts() {
    let dir = workspace("disconnect");
    let options = replay("disconnect.jsonl", &dir).then_replay(fixture("restart_new.jsonl"));
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+n");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+n");
    wait_for(&mut driver, "3 Session 3", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.type_text("unsent draft");
    driver.press("alt+1");
    send(&mut driver, "One");
    wait_for(&mut driver, "Partial one", WAIT);
    driver.press("alt+2");
    send(&mut driver, "Two");
    wait_for(&mut driver, "Partial two", WAIT);
    // A follow-up queued in a working tab waits once the agent is gone.
    driver.type_text("Then this");
    driver.press("alt+q");
    wait_for(&mut driver, "The agent disconnected during this turn", WAIT);
    wait_for(&mut driver, "Queued, paused", WAIT);
    assert!(screen(&driver).contains("(the agent disconnected;"));
    let text = screen(&driver);
    assert!(text.contains("What it finished is not known"), "{text}");
    assert!(
        text.contains("the agent disconnected (Ctrl+R restarts it)"),
        "{text}"
    );
    driver.press("alt+1");
    wait_for(&mut driver, "Partial one", WAIT);
    assert!(screen(&driver).contains("The agent disconnected during this turn"));
    // The idle tab is told too, and its draft stays, even when sent.
    driver.press("alt+3");
    wait_for(&mut driver, "unsent draft", WAIT);
    let text = screen(&driver);
    assert!(text.contains("The agent disconnected:"), "{text}");
    assert!(!text.contains("during this turn"), "{text}");
    driver.press("enter");
    wait_for(&mut driver, "Your prompt is kept", WAIT);
    assert!(screen(&driver).contains("unsent draft"));
    // Once gone, Ctrl+R restarts at once. This agent cannot reopen
    // sessions: each tab goes on in a new one, and says so.
    driver.press("ctrl+r");
    wait_for(&mut driver, "Reconnected in a new session", WAIT);
    wait_for(&mut driver, "╭─ Prompt", WAIT);
    driver.press("enter");
    wait_for(&mut driver, "❯ unsent draft", WAIT);
    driver.press("alt+1");
    wait_for(&mut driver, "Partial one", WAIT);
    assert!(screen(&driver).contains("Reconnected in a new session"));
    // The queued follow-up is still there, still paused: not sent again
    // on its own (the transcript's last quiet step checks).
    driver.press("alt+2");
    wait_for(&mut driver, "1. Then this", WAIT);
    assert!(screen(&driver).contains("Queued, paused"));
    finish(&mut driver, &handle);
}

#[test]
fn a_permission_prompt_open_when_the_agent_goes_asks_nothing_more() {
    let dir = workspace("perm-gone");
    let (mut driver, handle) = start("permission_disconnect.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Edit it");
    wait_for(&mut driver, "y  Allow once", WAIT);
    wait_for(&mut driver, "This no longer asks anything", WAIT);
    assert!(screen(&driver).contains("the agent disconnected"));
    // Choosing sends nothing (the transcript is over); Esc closes it.
    answer(&mut driver, "y");
    driver.settle();
    assert!(!screen(&driver).contains("y  Allow once"));
    wait_for(&mut driver, "The agent disconnected during this turn", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn a_write_under_review_when_the_agent_goes_is_not_written() {
    let dir = workspace("write-gone");
    std::fs::write(dir.join("notes.txt"), "old text\n").unwrap();
    let (mut driver, handle) = start("write_disconnect.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Edit notes");
    wait_for(&mut driver, "Review the edit", WAIT);
    wait_for(&mut driver, "This no longer asks anything", WAIT);
    answer(&mut driver, "y");
    driver.settle();
    assert!(!screen(&driver).contains("Review the edit"));
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "old text\n"
    );
    finish(&mut driver, &handle);
}

// Transcript navigation, activity and inspection (#871).

#[test]
fn reading_back_keeps_its_place_and_the_activity_list_goes_to_a_call() {
    let dir = workspace("activity");
    let (mut driver, handle) = start("activity.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Do the work");
    wait_for(&mut driver, "Meanwhile 20", WAIT);
    // At the end, nothing waits below.
    assert!(!screen(&driver).contains("reading back"));
    // The reader scrolls up while the agent is still working.
    driver.wheel(10, 10, -3);
    wait_for(
        &mut driver,
        "↑ reading back · End returns to the latest",
        WAIT,
    );
    // The activity list counts the calls by status, live, and goes to the
    // running one without opening it.
    driver.press("f3");
    wait_for(&mut driver, "Activity · Session 1", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1 all (38)"), "{text}");
    assert!(text.contains("2 running (1)"), "{text}");
    assert!(text.contains("3 failed (1)"), "{text}");
    assert!(text.contains("4 asking you (0)"), "{text}");
    driver.press("3");
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("Broken build"), "{text}");
    assert!(!text.contains("Quick look 1 "), "{text}");
    driver.press("2");
    driver.settle();
    driver.press("enter");
    wait_for(&mut driver, "▶ Run", WAIT);
    // The call is in view and selected.
    assert!(
        screen(&driver).contains("Slow tests"),
        "{}",
        screen(&driver)
    );
    // PageUp scrolls the conversation while the prompt has the focus: the
    // reader leaves the end, and what arrives after is counted, not shown.
    driver.press("pageup");
    wait_for(&mut driver, "new entries below", WAIT);
    let text = screen(&driver);
    assert!(!text.contains("Batch two."), "{text}");
    // End follows the end again.
    driver.press("end");
    wait_for(&mut driver, "Batch two.", WAIT);
    assert!(!screen(&driver).contains("new entries below"));
    // F4 shows the selected call whole.
    driver.press("f4");
    wait_for(&mut driver, "─ Tool call ─", WAIT);
    assert!(screen(&driver).contains("slow finished"));
    driver.press("escape");
    // The long output: its card shows the last 40 lines; inspected, all
    // 60, from the first.
    driver.press("f3");
    wait_for(&mut driver, "Activity", WAIT);
    driver.press("1");
    for _ in 0..15 {
        driver.press("down");
    }
    driver.press("i");
    wait_for(&mut driver, "60 lines: all the agent sent", WAIT);
    let text = screen(&driver);
    assert!(text.contains("Long listing"), "{text}");
    assert!(text.contains("│ out 1 "), "{text}");
    assert!(text.contains("\"command\": \"ls -R\""), "{text}");
    driver.press("escape");
    finish(&mut driver, &handle);
}

#[test]
fn each_tab_keeps_its_own_reading_place() {
    let dir = workspace("tabs-place");
    let (mut driver, handle) = start("activity.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Do the work");
    wait_for(&mut driver, "Meanwhile 20", WAIT);
    driver.wheel(10, 10, -5);
    wait_for(&mut driver, "reading back", WAIT);
    let before = screen(&driver);
    // A second tab, then back: the first is where it was left.
    driver.press("ctrl+n");
    wait_for(&mut driver, "2 Session 2", WAIT);
    driver.press("alt+1");
    driver.settle();
    let after = screen(&driver);
    let body = |s: &str| s.lines().skip(1).take(20).collect::<Vec<_>>().join("\n");
    assert_eq!(body(&before), body(&after));
    let _ = handle;
}

/// Past what a plain scroll view holds (4000 rows): the end still shows,
/// and the start is still there to scroll to.
#[test]
fn a_long_conversation_shows_its_end() {
    let dir = workspace("long");
    let mut steps = vec![
        r#"{"client": {"id": 0, "method": "initialize"}}"#.to_string(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#.into(),
        r#"{"client": {"id": 1, "method": "session/new"}}"#.into(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#.into(),
        r#"{"client": {"id": 2, "method": "session/prompt"}}"#.into(),
    ];
    for n in 1..=2500 {
        steps.push(format!(
            r#"{{"agent": {{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "s", "update": {{"sessionUpdate": "tool_call", "toolCallId": "c{n}", "title": "Call {n}", "kind": "read", "status": "completed", "content": [{{"type": "content", "content": {{"type": "text", "text": "result {n}"}}}}]}}}}}}}}"#
        ));
    }
    steps.push(
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#.into(),
    );
    let transcript = Transcript::parse(&steps.join("\n")).unwrap();
    let options = Options::new(Launch::replay(transcript, Some(WAIT)), &dir);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Read everything");
    // The turn's end comes after every one of its updates: once it has
    // ended, the last call has arrived, however slow the machine. The
    // ceiling is only for a turn that never ends.
    turn_ended(&mut driver, Duration::from_secs(600));
    let text = screen(&driver);
    assert!(text.contains("Call 2500"), "{text}");
    assert!(text.contains("1 line ✓"), "{text}");
    finish(&mut driver, &handle);
}

/// Waits for the running turn to end: the prompt box's title is the
/// prompt's again, not that the agent is working.
fn turn_ended(driver: &mut Driver, ceiling: Duration) {
    let start = std::time::Instant::now();
    loop {
        driver.settle();
        let text = screen(driver);
        if !text.contains("the agent is working") && text.contains("Prompt") {
            return;
        }
        assert!(start.elapsed() < ceiling, "the turn never ended:\n{text}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// Queued follow-ups (#870).

/// Alt+Q types and queues `text`.
fn queue(driver: &mut Driver, text: &str) {
    driver.type_text(text);
    driver.press("alt+q");
}

#[test]
fn queued_follow_ups_are_edited_then_sent_in_order_to_their_session() {
    let dir = workspace("queue");
    let (mut driver, handle) = start("queue.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+n");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("alt+1");
    send(&mut driver, "A");
    wait_for(&mut driver, "Working on A", WAIT);
    // Enter while the agent works queues the prompt, in view.
    send(&mut driver, "B");
    wait_for(&mut driver, "1. B", WAIT);
    queue(&mut driver, "C");
    queue(&mut driver, "D");
    wait_for(&mut driver, "3. D", WAIT);
    // Edit C: back in the prompt, changed, queued again (now last).
    driver.press("f5");
    wait_for(&mut driver, "Queued · Session 1", WAIT);
    driver.press("down");
    driver.press("e");
    wait_for(&mut driver, "│C ", WAIT);
    queue(&mut driver, " edited");
    wait_for(&mut driver, "3. C edited", WAIT);
    // Reorder and remove: C edited up twice, D out.
    driver.press("f5");
    wait_for(&mut driver, "Queued · Session 1", WAIT);
    driver.press("down");
    driver.press("down");
    driver.press("K");
    driver.press("K");
    driver.settle();
    driver.press("end");
    driver.press("d");
    driver.press("escape");
    wait_for(&mut driver, "2. B", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1. C edited"), "{text}");
    assert!(!text.contains(". D"), "{text}");
    // The second tab is in front when A ends: the follow-ups still go to
    // the first session (the transcript checks), one turn at a time.
    driver.press("alt+2");
    driver.settle();
    driver.press("alt+1");
    wait_for(&mut driver, "Did B", WAIT);
    let text = screen(&driver);
    let c = text.find("❯ C edited").expect(&text);
    let b = text.find("❯ B").expect(&text);
    assert!(c < b, "{text}");
    assert!(!text.contains("Queued"), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn a_prompt_queued_while_the_session_opens_goes_once_it_is_ready() {
    let dir = workspace("queue-opening");
    let (mut driver, handle) = start("queue_opening.jsonl", &dir);
    driver.settle();
    queue(&mut driver, "A");
    wait_for(&mut driver, "1. A", WAIT);
    // No turn ends before it: the session's opening sends it.
    wait_for(&mut driver, "Did A", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn a_cancelled_turn_pauses_the_queue_until_resumed() {
    let dir = workspace("queue-pause");
    let (mut driver, handle) = start("queue_pause.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "A");
    wait_for(&mut driver, "Working", WAIT);
    queue(&mut driver, "B");
    driver.press("escape");
    wait_for(&mut driver, "The turn was cancelled.", WAIT);
    wait_for(&mut driver, "Queued, paused", WAIT);
    assert!(screen(&driver).contains("the turn was cancelled; Alt+Q or r in F5 resumes"));
    // The transcript's quiet step fails if B goes now.
    std::thread::sleep(Duration::from_millis(1000));
    driver.settle();
    assert!(!screen(&driver).contains("❯ B"));
    driver.press("alt+q");
    wait_for(&mut driver, "Did B", WAIT);
    finish(&mut driver, &handle);
}

// What the 0.1.0 review (#962) made sure of.

/// A transcript of one prompt turn in session `s`, with `middle` (JSON
/// lines) between the prompt and its end.
fn turn(middle: &[String]) -> Transcript {
    let mut lines = vec![
        r#"{"client": {"method": "initialize"}}"#.to_string(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#.into(),
        r#"{"client": {"method": "session/new"}}"#.into(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#.into(),
        r#"{"client": {"method": "session/prompt"}}"#.into(),
    ];
    lines.extend(middle.iter().cloned());
    lines.push(
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#.into(),
    );
    Transcript::parse(&lines.join("\n")).unwrap()
}

/// Keys typed as a prompt opens (the user writing their next message) do
/// not answer it: `y` neither runs the command nor writes.
#[test]
fn keys_typed_as_a_prompt_opens_do_not_answer_it() {
    let dir = workspace("typed-ahead");
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    let transcript = turn(&[
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "terminal/create",
            "params": {"sessionId": "s", "command": "touch", "args": ["ran"]}}})
        .to_string(),
        r#"{"client": {"id": 9, "error": {"code": -32800}}}"#.into(),
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 10, "method": "fs/write_text_file",
            "params": {"sessionId": "s", "path": "$WORKSPACE/a.txt", "content": "ONE\n"}}})
        .to_string(),
        r#"{"client": {"id": 10, "error": {"code": -32800}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    // Typed on: nothing is taken.
    driver.type_text("yes, and also y");
    driver.press("y");
    assert!(screen(&driver).contains("The agent wants to run a command"));
    assert!(!dir.join("ran").exists());
    answer(&mut driver, "n");
    wait_for(&mut driver, "Review the edit", WAIT);
    driver.press("A y");
    assert!(screen(&driver).contains("Review the edit"));
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
    answer(&mut driver, "escape");
    finish(&mut driver, &handle);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
}

/// The command prompt says where its program comes from and how much of
/// its output is kept.
#[test]
fn a_command_prompt_names_a_relative_program_and_the_output_kept() {
    let dir = workspace("command-relative");
    let transcript = turn(&[
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "terminal/create",
            "params": {"sessionId": "s", "command": "./run.sh", "args": ["a b", "c"],
                "outputByteLimit": 1000}}})
        .to_string(),
        r#"{"client": {"id": 9, "error": {"code": -32800}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Run it");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    let text = screen(&driver);
    assert!(text.contains("$ ./run.sh 'a b' c"), "{text}");
    assert!(text.contains("given by a relative path"), "{text}");
    assert!(text.contains("1000 B of its output kept"), "{text}");
    answer(&mut driver, "n");
    finish(&mut driver, &handle);
}

/// Every read through Cornacai shows in the conversation, and a file whose
/// name usually holds secrets is read only if the user says so.
#[test]
fn reads_are_shown_and_secret_looking_ones_ask() {
    let dir = workspace("reads");
    std::fs::write(dir.join("notes.md"), "hello\n").unwrap();
    std::fs::write(dir.join(".env"), "TOKEN=x\n").unwrap();
    let read = |id: u32, name: &str| {
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": id, "method": "fs/read_text_file",
            "params": {"sessionId": "s", "path": format!("$WORKSPACE/{name}")}}})
        .to_string()
    };
    let transcript = turn(&[
        read(9, "notes.md"),
        r#"{"client": {"id": 9, "result": {"content": "hello\n"}}}"#.into(),
        read(10, ".env"),
        r#"{"client": {"id": 10, "error": {"code": -32800}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Look around");
    wait_for(&mut driver, "Read through Cornacai: notes.md (6 B)", WAIT);
    wait_for(&mut driver, "Files of this name usually hold secrets", WAIT);
    answer(&mut driver, "n");
    wait_for(&mut driver, "Refused the read of .env", WAIT);
    finish(&mut driver, &handle);
}

/// What a write's diff could hide is shown: a bidirectional control as its
/// code point. A write too large for hunks is taken or left whole.
#[test]
fn a_review_shows_hidden_characters_and_a_huge_write_whole() {
    let dir = workspace("review-hidden");
    std::fs::write(dir.join("a.rs"), "let ok = 1;\n").unwrap();
    let huge = "x\n".repeat(3 << 20);
    let transcript = turn(&[
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
            "params": {"sessionId": "s", "path": "$WORKSPACE/a.rs",
                "content": "let ok = 1; /*\u{202e} } \u{2066}*/\n"}}})
        .to_string(),
        r#"{"client": {"id": 9, "error": {"code": -32800}}}"#.into(),
        serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 10, "method": "fs/write_text_file",
            "params": {"sessionId": "s", "path": "$WORKSPACE/big.txt", "content": huge}}})
        .to_string(),
        r#"{"client": {"id": 10, "result": {}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Edit");
    wait_for(&mut driver, "Review the edit", WAIT);
    wait_for(&mut driver, "<U+202E>", WAIT);
    assert!(screen(&driver).contains("<U+2066>"));
    answer(&mut driver, "escape");
    wait_for(&mut driver, "Too large to review line by line", WAIT);
    answer(&mut driver, "y");
    wait_for(&mut driver, "Wrote big.txt", WAIT);
    finish(&mut driver, &handle);
    assert_eq!(std::fs::read_to_string(dir.join("big.txt")).unwrap(), huge);
}

/// A link in the agent's answer shows where it goes; only web and mail
/// links stay links.
#[test]
fn links_in_an_answer_show_their_targets() {
    let dir = workspace("links");
    let chunk = |text: &str| {
        serde_json::json!({"agent": {"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": text}}}}})
        .to_string()
    };
    let transcript = turn(&[chunk(
        "See [the guide](https://example.com/guide) and [this](file:///etc/hosts).",
    )]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Where?");
    wait_for(&mut driver, "See the guide", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("the guide (https://example.com/guide)"),
        "{text}"
    );
    assert!(text.contains("this (file:///etc/hosts)"), "{text}");
    finish(&mut driver, &handle);
}

/// A 50 MB answer in one chunk is cut at the entry's bound, and the app
/// goes on.
#[test]
fn a_huge_answer_is_cut_and_the_app_goes_on() {
    let dir = workspace("huge-answer");
    let text = "word ".repeat(10 << 20);
    let transcript = turn(&[serde_json::json!({"agent": {"jsonrpc": "2.0",
        "method": "session/update", "params": {"sessionId": "s", "update": {
            "sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": text}}}}})
    .to_string()]);
    let started = std::time::Instant::now();
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Think hard");
    wait_for(&mut driver, "Thinking", Duration::from_secs(60));
    // Folded, the thought shows its last line: the note that it was cut.
    wait_for(&mut driver, "Cut at 8 MiB", Duration::from_secs(60));
    // The app goes on: the turn ends and the prompt takes the next
    // message. Looked for while the agent is still there: `finish` closes
    // it, and from then on the prompt box says the agent disconnected, so
    // "Prompt" after it showed only when the screen was read between the
    // turn's end and the disconnection.
    wait_for(&mut driver, "╭─ Prompt", Duration::from_secs(60));
    finish(&mut driver, &handle);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

// One prompt for every question: the safe choice has the focus.

/// A session whose turn makes the agent's requests `middle`, each
/// followed by what the client must answer.
fn asked(name: &str, middle: &[String]) -> (Driver, Handle, PathBuf) {
    let dir = workspace(name);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(turn(middle), Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    (driver, handle, dir)
}

#[test]
fn enter_on_a_permission_prompt_rejects_by_default() {
    let request = serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9,
        "method": "session/request_permission", "params": {"sessionId": "s",
        "toolCall": {"toolCallId": "t1", "title": "rm -rf build", "kind": "execute",
            "rawInput": {"command": "rm -rf build"}},
        "options": [
            {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
            {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
            {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}}});
    let (mut driver, handle, _dir) = asked(
        "focus-permission",
        &[
            request.to_string(),
            r#"{"client": {"id": 9, "result": {"outcome": {"outcome": "selected", "optionId": "no"}}}}"#
                .into(),
        ],
    );
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    // The bar is on the refusal, and Enter takes it.
    let text = screen(&driver);
    let bar = text.lines().find(|l| l.contains("▌")).unwrap_or("");
    assert!(bar.contains("n  Reject"), "{text}");
    answer(&mut driver, "enter");
    finish(&mut driver, &handle);
}

#[test]
fn a_permission_with_no_way_to_refuse_answers_nothing_by_default() {
    let request = serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9,
        "method": "session/request_permission", "params": {"sessionId": "s",
        "toolCall": {"toolCallId": "t1", "title": "Deploy", "kind": "other"},
        "options": [{"optionId": "go", "name": "Go ahead", "kind": "allow_once"}]}}});
    let (mut driver, handle, _dir) = asked(
        "focus-permission-all",
        &[
            request.to_string(),
            r#"{"client": {"id": 9, "result": {"outcome": {"outcome": "cancelled"}}}}"#.into(),
        ],
    );
    wait_for(&mut driver, "The agent wants to use a tool", WAIT);
    assert!(screen(&driver).contains("n  Answer nothing"));
    answer(&mut driver, "enter");
    finish(&mut driver, &handle);
}

#[test]
fn enter_on_a_command_prompt_refuses_by_default() {
    let request = serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9,
        "method": "terminal/create",
        "params": {"sessionId": "s", "command": "touch", "args": ["ran"]}}});
    let (mut driver, handle, dir) = asked(
        "focus-command",
        &[
            request.to_string(),
            r#"{"client": {"id": 9, "error": {"code": -32800}}}"#.into(),
        ],
    );
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    let text = screen(&driver);
    // The command runs in the workspace, by name.
    assert!(text.contains("In the workspace"), "{text}");
    let bar = text.lines().find(|l| l.contains("▌")).unwrap_or("");
    assert!(bar.contains("n  Refuse"), "{text}");
    answer(&mut driver, "enter");
    finish(&mut driver, &handle);
    assert!(!dir.join("ran").exists());
}

#[test]
fn enter_on_a_secret_read_prompt_refuses_by_default() {
    let dir = workspace("focus-read");
    std::fs::write(dir.join(".env"), "TOKEN=1\n").unwrap();
    let request = serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9,
        "method": "fs/read_text_file",
        "params": {"sessionId": "s", "path": "$WORKSPACE/.env"}}});
    let transcript = turn(&[
        request.to_string(),
        r#"{"client": {"id": 9, "error": {}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "read a secret-looking file", WAIT);
    let text = screen(&driver);
    let bar = text.lines().find(|l| l.contains("▌")).unwrap_or("");
    assert!(bar.contains("n  Refuse"), "{text}");
    answer(&mut driver, "enter");
    finish(&mut driver, &handle);
}

#[test]
fn enter_on_the_sign_in_prompt_signs_in_with_nothing() {
    let dir = workspace("focus-signin");
    let (mut driver, handle) = start("signin_refused.jsonl", &dir);
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    let text = screen(&driver);
    let bar = text.lines().find(|l| l.contains("▌")).unwrap_or("");
    assert!(bar.contains("n  Not now"), "{text}");
    answer(&mut driver, "enter");
    wait_for(&mut driver, "Not signed in", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn the_review_opens_on_its_first_hunk_and_y_can_write_every_hunk() {
    let dir = workspace("focus-review");
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    let request = serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9,
        "method": "fs/write_text_file",
        "params": {"sessionId": "s", "path": "$WORKSPACE/a.txt", "content": "one\nTWO\n"}}});
    let transcript = turn(&[
        request.to_string(),
        r#"{"client": {"id": 9, "result": {}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "Review the edit · +1 −1", WAIT);
    // A hunk is selected as it opens, headed as a panel.
    let text = screen(&driver);
    assert!(text.contains("╭─ Hunk 1 · line 2 ─"), "{text}");
    assert!(text.contains("│ 2   - two"), "{text}");
    // Nothing accepted: `y` asks, and its `y` writes every hunk.
    answer(&mut driver, "y");
    wait_for(&mut driver, "Nothing is accepted yet", WAIT);
    answer(&mut driver, "y");
    finish(&mut driver, &handle);
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).unwrap(),
        "one\nTWO\n"
    );
}

#[test]
fn a_accepts_the_hunk_the_review_opens_on() {
    let dir = workspace("focus-accept");
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    let request = serde_json::json!({"agent": {"jsonrpc": "2.0", "id": 9,
        "method": "fs/write_text_file",
        "params": {"sessionId": "s", "path": "$WORKSPACE/a.txt", "content": "one\nTWO\n"}}});
    let transcript = turn(&[
        request.to_string(),
        r#"{"client": {"id": 9, "result": {}}}"#.into(),
    ]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "Review the edit", WAIT);
    answer(&mut driver, "a");
    wait_for(&mut driver, "y writes 1 of 1 hunk", WAIT);
    driver.press("y");
    finish(&mut driver, &handle);
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).unwrap(),
        "one\nTWO\n"
    );
}

// Help, hints, the welcome, the status bar, scrolling, Ctrl+C, tool cards,
// editing, tabs and sizes: the overhaul's behaviour.

/// One `session/update` for session `s`, as a transcript line.
fn update(update: serde_json::Value) -> String {
    serde_json::json!({"agent": {"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "s", "update": update}}})
    .to_string()
}

/// A transcript whose session is `s` and that never gets a prompt.
fn idle() -> Transcript {
    Transcript::parse(
        &[
            r#"{"client": {"method": "initialize"}}"#,
            r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1, "agentInfo": {"name": "quiet", "version": "1"}}}}"#,
            r#"{"client": {"method": "session/new"}}"#,
            r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#,
        ]
        .join("\n"),
    )
    .unwrap()
}

#[test]
fn an_empty_session_says_what_to_do_and_help_opens_from_the_prompt() {
    let dir = workspace("welcome");
    let (mut driver, _handle) = start_with(Options::new(Launch::replay(idle(), Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains(concat!("Cornacai ", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
    assert!(text.contains("send what you typed to the agent"), "{text}");
    assert!(text.contains("? or f1   every key"), "{text}");
    // `?` in the empty prompt opens the help, made from the bindings; it is
    // not typed.
    driver.type_text("?");
    wait_for(&mut driver, "Cornacai · keys", WAIT);
    let text = screen(&driver);
    assert!(text.contains("quit"), "{text}");
    // No key is listed twice.
    assert_eq!(text.matches("ctrl+q").count(), 1, "{text}");
    assert_eq!(text.matches("new session").count(), 1, "{text}");
    driver.press("escape");
    driver.settle();
    assert!(!screen(&driver).contains("Cornacai · keys"));
    // F1 does too; and a `?` after other text is only a character.
    driver.press("f1");
    wait_for(&mut driver, "Cornacai · keys", WAIT);
    driver.press("escape");
    driver.type_text("why?");
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("│why?"), "{text}");
    assert!(!text.contains("Cornacai · keys"), "{text}");
}

#[test]
fn the_hints_row_keeps_help_and_quit_at_every_width() {
    for columns in [80u16, 90, 100, 110] {
        let dir = workspace(&format!("hints-{columns}"));
        let (app, _handle) = app(replay("modes.jsonl", &dir).shell_command(vec!["sh".into()]));
        let mut driver = app.driver(columns, 24);
        wait_for(&mut driver, "Prompt", WAIT);
        let text = screen(&driver);
        let hints = text.lines().last().unwrap();
        assert!(hints.contains("Enter send"), "{columns}: {hints}");
        assert!(hints.contains("F1 help"), "{columns}: {hints}");
        assert!(hints.contains("Ctrl+Q quit"), "{columns}: {hints}");
        // Each key once.
        assert_eq!(hints.matches("Shift+Tab").count(), 1, "{columns}: {hints}");
    }
}

#[test]
fn the_status_bar_shows_the_agents_context_use_and_cost() {
    let transcript = turn(&[
        update(
            serde_json::json!({"sessionUpdate": "usage_update", "used": 48000,
            "size": 200000, "cost": {"amount": 0.42, "currency": "USD"}}),
        ),
        update(serde_json::json!({"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "Counted."}})),
    ]);
    let dir = workspace("usage");
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    assert!(!screen(&driver).contains("context"));
    send(&mut driver, "Go");
    wait_for(&mut driver, "Counted.", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let text = screen(&driver);
    let status = text.lines().rev().nth(1).unwrap();
    assert!(status.contains("24% context"), "{text}");
    assert!(status.contains("48k of 200k"), "{text}");
    assert!(status.contains("$0.42"), "{text}");
    assert!(status.contains("the agent"), "{text}");
}

#[test]
fn ctrl_c_asks_before_quitting_and_cancels_a_running_turn() {
    let dir = workspace("ctrl-c");
    let (mut driver, handle) = start("cancel.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    // Idle: a question, with staying in focus. It never quits by itself.
    driver.press("ctrl+c");
    wait_for(&mut driver, "Quit Cornacai?", WAIT);
    let text = screen(&driver);
    let bar = text.lines().find(|l| l.contains("▌")).unwrap_or("");
    assert!(bar.contains("n  Stay"), "{text}");
    answer(&mut driver, "enter");
    driver.settle();
    assert!(!driver.is_done());
    assert!(!screen(&driver).contains("Quit Cornacai?"));
    // A turn running: Ctrl+C cancels it, as Esc does.
    send(&mut driver, "Do it");
    wait_for(&mut driver, "the agent is working", WAIT);
    driver.press("ctrl+c");
    wait_for(&mut driver, "The turn was cancelled.", WAIT);
    assert!(!driver.is_done());
    finish(&mut driver, &handle);
}

/// A cancel asked the moment a prompt is sent, before the prompt (which
/// goes from a thread of its own) is written: it reaches the agent after
/// the prompt, not before it, where it would cancel nothing and the turn
/// would run on under "cancelling…".
#[test]
fn a_cancel_right_after_sending_reaches_the_agent_after_the_prompt() {
    for round in 0..20 {
        let dir = workspace(&format!("cancel-at-once-{round}"));
        let (mut driver, handle) = start("cancel.jsonl", &dir);
        wait_for(&mut driver, "Prompt", WAIT);
        send(&mut driver, "Do it");
        // No wait: the turn is open as soon as it is sent.
        driver.press("ctrl+c");
        wait_for(&mut driver, "The turn was cancelled.", WAIT);
        assert!(!driver.is_done());
        finish(&mut driver, &handle);
    }
}

#[test]
fn a_call_left_open_when_its_turn_ends_stops_spinning() {
    let transcript = turn(&[
        update(
            serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "t1",
            "title": "Read src/main.rs", "kind": "read", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "a\nb\nc"}}]}),
        ),
        update(
            serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "t2",
            "title": "Searching for `main`", "kind": "search", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "x:1\ny:2"}}]}),
        ),
        update(
            serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "t3",
            "title": "cargo build", "kind": "execute", "status": "in_progress",
            "rawInput": {"command": "cargo build"}}),
        ),
    ]);
    let dir = workspace("open-call");
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "stopped: the turn ended", WAIT);
    finish(&mut driver, &handle);
    let text = screen(&driver);
    // One verb and what it acts on; what came of it, not its last line.
    let line = |what: &str| {
        text.lines()
            .find(|l| l.contains(what))
            .unwrap_or("")
            .to_string()
    };
    assert!(line("▸ Read src/main.rs").contains("3 lines ✓"), "{text}");
    assert!(line("▸ Search for main").contains("2 matches ✓"), "{text}");
    assert!(line("▸ Run cargo build").contains("■"), "{text}");
    assert!(!text.contains("Read Read"), "{text}");
}

#[test]
fn a_slash_lists_the_agents_commands_and_the_prompt_edits_like_a_shell() {
    let transcript = Transcript::parse(
        &[
            r#"{"client": {"method": "initialize"}}"#.to_string(),
            r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#.into(),
            r#"{"client": {"method": "session/new"}}"#.into(),
            r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#.into(),
            update(
                serde_json::json!({"sessionUpdate": "available_commands_update",
                "availableCommands": [
                    {"name": "compact", "description": "Summarise the conversation"},
                    {"name": "review", "description": "Review the current changes"},
                    {"name": "init", "description": "Write an AGENTS.md"}]}),
            ),
        ]
        .join("\n"),
    )
    .unwrap();
    let dir = workspace("slash");
    let (mut driver, _handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "one of the agent's commands", WAIT);
    driver.type_text("/");
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("compact"), "{text}");
    assert!(text.contains("Summarise the conversation"), "{text}");
    assert!(text.contains("review"), "{text}");
    // Letters in order are enough: `rvw` finds `review`.
    driver.type_text("rvw");
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("Review the current changes"), "{text}");
    assert!(!text.contains("Summarise the conversation"), "{text}");
    // The list stays clear of the prompt's border.
    assert!(text.contains("╭─ Prompt ─"), "{text}");
    driver.press("enter");
    driver.settle();
    assert!(screen(&driver).contains("│/review"), "{}", screen(&driver));
    // A shell's keys: to the line's start, kill to its end, and back.
    driver.press("ctrl+u");
    driver.type_text("one two three");
    driver.press("ctrl+a");
    driver.type_text("zero ");
    driver.press("ctrl+e ctrl+w");
    driver.settle();
    assert!(
        screen(&driver).contains("│zero one two "),
        "{}",
        screen(&driver)
    );
    driver.press("ctrl+a ctrl+k");
    driver.settle();
    assert!(
        screen(&driver).contains("│Ask the agent…"),
        "{}",
        screen(&driver)
    );
    // Alt+Enter and Ctrl+J add a line.
    driver.type_text("a");
    driver.press("alt+enter");
    driver.type_text("b");
    driver.press("ctrl+j");
    driver.type_text("c");
    driver.settle();
    let text = screen(&driver);
    assert!(
        text.contains("│a ") && text.contains("│b ") && text.contains("│c "),
        "{text}"
    );
}

#[test]
fn a_paste_of_several_lines_stays_one_draft() {
    let dir = workspace("paste");
    let (mut driver, _handle) = start_with(Options::new(Launch::replay(idle(), Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    driver.event(rich_intuituive::interact::Event::Paste(
        "first line\nsecond line\n? third".into(),
    ));
    driver.settle();
    let text = screen(&driver);
    // Nothing is sent, and the `?` in it opens nothing.
    assert!(text.contains("│first line"), "{text}");
    assert!(text.contains("│second line"), "{text}");
    assert!(text.contains("│? third"), "{text}");
    assert!(!text.contains("Cornacai · keys"), "{text}");
}

#[test]
fn a_tab_closes_and_the_last_one_stays() {
    let dir = workspace("close-tab");
    let (mut driver, _handle) = start("sessions.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+n");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("alt+w");
    driver.settle();
    let text = screen(&driver);
    assert!(!text.contains("2 Session 2"), "{text}");
    assert!(text.contains("1 Session 1"), "{text}");
    driver.press("alt+w");
    wait_for(&mut driver, "The last tab stays open", WAIT);
}

#[test]
fn a_tab_keeps_its_width_while_its_turn_runs() {
    let dir = workspace("tab-width");
    let (app, _handle) = app(replay("sessions.jsonl", &dir));
    let mut driver = app.driver(80, 24);
    wait_for(&mut driver, "Prompt", WAIT);
    let styled = |driver: &Driver| {
        rich_intuituive::testing::styled(driver)
            .lines()
            .next()
            .unwrap()
            .to_string()
    };
    // The busy mark has its cell whether it shows or not.
    assert!(styled(&driver).starts_with("[bold underline] 1 Session 1   [/]"));
    send(&mut driver, "First");
    wait_for(&mut driver, "the agent is working", WAIT);
    assert!(styled(&driver).starts_with("[bold underline] 1 Session 1 … [/]"));
}

#[test]
fn the_shell_pane_zooms_and_resizes() {
    let dir = workspace("shell-zoom");
    let options = replay("stream.jsonl", &dir).shell_command(vec!["sh".into()]);
    let (app, _handle) = app(options);
    let mut driver = app.driver(120, 30);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+t");
    wait_for(&mut driver, "─ Shell ─", WAIT);
    let column = |driver: &Driver| {
        screen(driver)
            .lines()
            .find_map(|l| l.find("─ Shell ─"))
            .unwrap()
    };
    let at = column(&driver);
    // Alt+= widens the pane: its border moves left.
    driver.press("alt+=");
    driver.settle();
    assert!(column(&driver) < at, "{}", screen(&driver));
    // Alt+Z gives it the whole screen, and back.
    driver.press("alt+z");
    driver.settle();
    let text = screen(&driver);
    assert!(!text.contains("─ Prompt ─"), "{text}");
    assert!(
        text.lines().next().unwrap().starts_with("╭─ Shell ─"),
        "{text}"
    );
    driver.press("alt+z");
    driver.settle();
    assert!(screen(&driver).contains("─ Prompt ─"));
    driver.press("ctrl+t");
    driver.settle();
    assert!(!screen(&driver).contains("─ Shell ─"));
}

#[test]
fn a_terminal_too_small_says_so_and_comes_back() {
    let dir = workspace("small");
    let (app, _handle) = app(Options::new(Launch::replay(idle(), Some(WAIT)), &dir));
    let mut driver = app.driver(100, 30);
    wait_for(&mut driver, "Prompt", WAIT);
    for (columns, rows) in [(40, 10), (20, 5)] {
        driver.resize(columns, rows);
        driver.settle();
        let text = screen(&driver);
        assert!(text.contains("needs 50"), "{columns}x{rows}: {text}");
        assert!(!text.contains("Prompt"), "{columns}x{rows}: {text}");
    }
    driver.resize(100, 30);
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("─ Prompt ─"), "{text}");
    assert!(!text.contains("needs 50"), "{text}");
}

#[test]
fn prose_keeps_a_measure_on_a_wide_terminal() {
    let words = "word ".repeat(120);
    let transcript = turn(&[update(
        serde_json::json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": words}}),
    )]);
    let dir = workspace("measure");
    let (app, handle) = app(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    let mut driver = app.driver(200, 40);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Go");
    wait_for(&mut driver, "word word", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let widest = screen(&driver)
        .lines()
        .filter(|l| l.starts_with("word"))
        .map(|l| l.trim_end_matches(['│', '┃', ' ']).chars().count())
        .max()
        .unwrap();
    assert!((80..=100).contains(&widest), "{widest}");
}

#[test]
fn with_no_colour_only_attributes_are_drawn() {
    let dir = workspace("no-colour");
    let (app, handle) = app(replay("permission.jsonl", &dir));
    let console = rich_intuituive::rich::Console::builder()
        .color_system(None)
        .force_terminal(true)
        .build();
    let mut driver = app.console(console).driver(100, 30);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Fix the config");
    wait_for(&mut driver, "The agent wants to edit a file", WAIT);
    answer(&mut driver, "2");
    wait_for(&mut driver, "The config is fixed.", WAIT);
    finish(&mut driver, &handle);
    let output = driver.finish();
    // No colour sequence at all: no 38/48 (extended), no 30-37, 40-47,
    // 90-97 or 100-107 parameter.
    let mut rest = output.as_str();
    while let Some(at) = rest.find("\x1b[") {
        rest = &rest[at + 2..];
        let end = rest.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(0);
        if rest[end..].starts_with('m') {
            for code in rest[..end].split(';').filter_map(|p| p.parse::<u16>().ok()) {
                assert!(
                    !matches!(code, 30..=38 | 40..=48 | 90..=97 | 100..=107),
                    "a colour sequence: {:?}",
                    &rest[..end]
                );
            }
        }
    }
}

#[test]
fn a_conversation_is_kept_and_shown_again_when_the_agent_cannot_replay_it() {
    let dir = workspace("kept");
    let store = dir.join("state").join("sessions.jsonl");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    let transcript = |answer: &str| {
        Transcript::parse(
            &[
                r#"{"client": {"method": "initialize"}}"#.to_string(),
                r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#
                    .into(),
                r#"{"client": {"method": "session/new"}}"#.into(),
                r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "kept-1"}}}"#
                    .into(),
                r#"{"client": {"method": "session/prompt"}}"#.into(),
                serde_json::json!({"agent": {"jsonrpc": "2.0", "method": "session/update",
                    "params": {"sessionId": "kept-1", "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": answer}}}}})
                .to_string(),
                r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#
                    .into(),
            ]
            .join("\n"),
        )
        .unwrap()
    };
    {
        let options = Options::new(
            Launch::replay(transcript("The answer was 42."), Some(WAIT)),
            &dir,
        )
        .session_file(&store)
        .keep_conversations(true);
        let (mut driver, handle) = start_with(options);
        wait_for(&mut driver, "Prompt", WAIT);
        send(&mut driver, "What was it?");
        wait_for(&mut driver, "The answer was 42.", WAIT);
        finish(&mut driver, &handle);
    }
    // A new run, with an agent that offers no session/load: Ctrl+O shows
    // the conversation from Cornacai's own record, over a new session.
    let again = Transcript::parse(
        &[
            r#"{"client": {"method": "initialize"}}"#,
            r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
            r#"{"client": {"method": "session/new"}}"#,
            r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "fresh-1"}}}"#,
            r#"{"client": {"method": "session/new"}}"#,
            r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "fresh-2"}}}"#,
        ]
        .join("\n"),
    )
    .unwrap();
    let options = Options::new(Launch::replay(again, Some(WAIT)), &dir)
        .session_file(&store)
        .keep_conversations(true);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    assert!(!screen(&driver).contains("The answer was 42."));
    driver.press("ctrl+o");
    wait_for(&mut driver, "Reopen a session", WAIT);
    // The newest is the session just opened; the kept one is below it.
    driver.press("down enter");
    wait_for(&mut driver, "The answer was 42.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("❯ What was it?"), "{text}");
    assert!(text.contains("Cornacai's own record"), "{text}");
    finish(&mut driver, &handle);
    // The record is the user's alone.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let kept = std::fs::read_dir(store.parent().unwrap().join("conversations"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(kept.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn nothing_of_a_conversation_is_written_unless_asked() {
    let dir = workspace("unkept");
    let store = dir.join("state").join("sessions.jsonl");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    let transcript = turn(&[update(
        serde_json::json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "Said."}}),
    )]);
    let options = Options::new(Launch::replay(transcript, Some(WAIT)), &dir).session_file(&store);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "A private question");
    wait_for(&mut driver, "Said.", WAIT);
    finish(&mut driver, &handle);
    driver.press("ctrl+q");
    let state = store.parent().unwrap();
    assert!(!state.join("conversations").exists());
    assert!(!state.join("history").exists());
}

// The end of an answer (#1040): once the turn ends, the view following
// the end shows the answer's last words, at any width.

/// A turn whose answer is `answer`, streamed in chunks of about 40
/// characters, its last words in the last one; then a second, empty
/// turn, so the agent stays connected while the first's end is checked.
fn answered(answer: &str) -> Transcript {
    let chars: Vec<char> = answer.chars().collect();
    let mut lines = vec![
        r#"{"client": {"method": "initialize"}}"#.to_string(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#.into(),
        r#"{"client": {"method": "session/new"}}"#.into(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#.into(),
        r#"{"client": {"method": "session/prompt"}}"#.into(),
    ];
    lines.extend(chars.chunks(40).map(|piece| {
        update(serde_json::json!({"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": piece.iter().collect::<String>()}}))
    }));
    lines.extend([
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#.into(),
        r#"{"client": {"method": "session/prompt"}}"#.into(),
        r#"{"agent": {"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}}"#.into(),
    ]);
    Transcript::parse(&lines.join("\n")).unwrap()
}

#[test]
fn an_answers_last_words_are_on_screen_when_its_turn_ends() {
    // Prose longer than the screen is tall, its paragraphs wrapping at
    // the measure (100 columns) or the screen's width.
    let filler = "A paragraph long enough to wrap: it says the same thing twice so that it \
                  takes more than one row on a screen of any width, which it does, and then it \
                  says it once more for good measure.\n\n"
        .repeat(8);
    let endings = [
        // A last paragraph without a newline after it, its last line
        // wrapping (the reported answer).
        "You're welcome! Good luck with the real cleaning. If you want help with the digital \
         kind later, just ask. Zebrafinch."
            .to_string(),
        // The same, ending in a newline.
        "You're welcome! Good luck with the real cleaning. If you want help with the digital \
         kind later, just ask. Zebrafinch.\n"
            .to_string(),
        // A list whose last item wraps.
        "Next:\n\n- Sweep the floor and then the stairs.\n- Wipe every shelf in the kitchen, \
         then the ones in the hall, and the windowsills while you are at it. Zebrafinch.\n"
            .to_string(),
        // A code block.
        "Run this:\n\n```sh\nmake clean\necho Zebrafinch\n```\n".to_string(),
    ];
    for (n, ending) in endings.iter().enumerate() {
        for (width, height) in [
            (80, 24),
            (100, 24),
            (120, 24),
            (160, 24),
            (120, 40),
            (160, 40),
        ] {
            let dir = workspace(&format!("answer-end-{n}-{width}x{height}"));
            let transcript = answered(&format!("{filler}{ending}"));
            let (app, handle) = app(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
            let mut driver = app.driver(width, height);
            wait_for(&mut driver, "Prompt", WAIT);
            send(&mut driver, "Thanks anyway");
            // The turn's end comes after its last chunk.
            turn_ended(&mut driver, Duration::from_secs(600));
            let text = screen(&driver);
            assert!(
                text.contains("Zebrafinch"),
                "ending {n} at {width}x{height}: the answer's last words are not shown:\n{text}"
            );
            send(&mut driver, "Bye");
            finish(&mut driver, &handle);
        }
    }
}

// A host program: the first prompt, how turns end, a follow-up, the
// starting mode (#1045).

/// What a host was told, turn by turn.
type Told = std::sync::Arc<std::sync::Mutex<Vec<cornacai::TurnEnd>>>;

/// `options` with an `on_turn_end` that records each turn and answers the
/// `n`th with `answers[n]` (waiting once they run out).
fn recording(options: Options, answers: Vec<cornacai::Next>) -> (Options, Told) {
    let told = Told::default();
    let record = told.clone();
    let mut answers = answers.into_iter();
    let options = options.on_turn_end(move |turn| {
        record.lock().unwrap().push(turn.clone());
        answers.next().unwrap_or(cornacai::Next::Wait)
    });
    (options, told)
}

/// How each turn the host was told of ended.
fn ends(told: &Told) -> Vec<cornacai::Ended> {
    told.lock()
        .unwrap()
        .iter()
        .map(|t| t.ended.clone())
        .collect()
}

/// A transcript of `lines` after `initialize`.
fn after_initialize(lines: &[&str]) -> Transcript {
    let mut all = vec![
        r#"{"client": {"method": "initialize"}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
    ];
    all.extend(lines);
    Transcript::parse(&all.join("\n")).unwrap()
}

const NEW_S: [&str; 2] = [
    r#"{"client": {"method": "session/new"}}"#,
    r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}"#,
];

/// `session/new` answered with two modes, the session opening in `auto`.
const NEW_WITH_MODES: [&str; 2] = [
    r#"{"client": {"method": "session/new"}}"#,
    r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s", "modes": {"currentModeId": "auto", "availableModes": [{"id": "auto", "name": "Auto"}, {"id": "ask", "name": "Ask first"}]}}}}"#,
];

/// The client's prompt `text` in session `s`.
fn prompt_of(text: &str) -> String {
    serde_json::json!({"client": {"method": "session/prompt", "params": {"sessionId": "s",
        "prompt": [{"type": "text", "text": text}]}}})
    .to_string()
}

/// The agent says `text`.
fn says(text: &str) -> String {
    update(serde_json::json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": text}}))
}

/// The agent ends request `id` with `reason`.
fn stops(id: u64, reason: &str) -> String {
    serde_json::json!({"agent": {"jsonrpc": "2.0", "id": id, "result": {"stopReason": reason}}})
        .to_string()
}

/// With no host option set, nothing is sent until the person sends it:
/// the transcript's quiet step fails on any prompt.
#[test]
fn with_no_host_nothing_is_sent_until_the_person_sends_it() {
    let dir = workspace("host-none");
    let transcript = after_initialize(&[NEW_S[0], NEW_S[1], r#"{"quiet": 400}"#]);
    let (mut driver, handle) =
        start_with(Options::new(Launch::replay(transcript, Some(WAIT)), &dir));
    wait_for(&mut driver, "Prompt", WAIT);
    finish(&mut driver, &handle);
    assert!(!screen(&driver).contains("host program"));
}

/// The first prompt goes once the session opens, and the conversation
/// shows it as the host's. The agent's permission request still asks the
/// person: the host is told nothing, and can answer nothing, until the
/// turn has ended.
#[test]
fn a_hosts_first_prompt_is_sent_when_the_session_opens_and_permissions_stay_the_persons() {
    let dir = workspace("host-first");
    std::fs::write(dir.join("config.json"), "{\n  \"debug\": false\n}\n").unwrap();
    let (options, told) = recording(
        replay("permission.jsonl", &dir).first_prompt("Fix the config"),
        vec![],
    );
    let (mut driver, handle) = start_with(options);
    // Nothing typed: the prompt is the host's.
    wait_for(&mut driver, "The agent wants to edit a file", WAIT);
    let text = screen(&driver);
    assert!(text.contains("From the host program:"), "{text}");
    assert!(text.contains("❯ Fix the config"), "{text}");
    // The permission waits for the person, however long: the host has not
    // been asked anything.
    driver.advance(Duration::from_secs(5));
    driver.settle();
    assert!(screen(&driver).contains("y  Allow once"));
    assert!(told.lock().unwrap().is_empty());
    answer(&mut driver, "2");
    wait_for(&mut driver, "The config is fixed.", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].session_id, "sess_p");
    assert_eq!(told[0].ended, cornacai::Ended::Stopped("end_turn".into()));
    assert_eq!(told[0].last_message, "The config is fixed.");
    assert!(told[0].from_host);
    // Sent once: the conversation holds it once.
    assert_eq!(screen(&driver).matches("❯ Fix the config").count(), 1);
}

/// A sign-in before the session opens does not lose the first prompt, and
/// a sign-in the prompt itself needs sends it again once, as the agent
/// never took it: the transcript fails on any other prompt.
#[test]
fn a_sign_in_neither_loses_a_hosts_first_prompt_nor_sends_it_twice() {
    let dir = workspace("host-signin");
    let (options, told) = recording(replay("signin.jsonl", &dir).first_prompt("Hello"), vec![]);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    // Not sent while there is no session.
    assert!(!screen(&driver).contains("❯ Hello"));
    answer(&mut driver, "2");
    wait_for(&mut driver, "Signed in with Use an API key.", WAIT);
    // It goes by itself, fails for want of a sign-in, and goes again.
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    answer(&mut driver, "1");
    wait_for(&mut driver, "Hello, signed-in user.", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let text = screen(&driver);
    assert_eq!(text.matches("❯ Hello").count(), 1, "{text}");
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].last_message, "Hello, signed-in user.");
}

/// A restart before the first prompt could go does not lose it: the
/// session did not open under the first agent, and it goes under the
/// second.
#[test]
fn a_restart_before_a_hosts_first_prompt_went_does_not_lose_it() {
    let dir = workspace("host-restart-before");
    let first = after_initialize(&[
        NEW_S[0],
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "error": {"code": -32603, "message": "No room"}}}"#,
        r#"{"quiet": 300}"#,
    ]);
    let second = after_initialize(&[
        NEW_S[0],
        NEW_S[1],
        &prompt_of("Do the job"),
        &says("Job done."),
        &stops(2, "end_turn"),
    ]);
    let (options, told) = recording(
        Options::new(Launch::replay(first, Some(WAIT)), &dir)
            .then_replay(second)
            .first_prompt("Do the job"),
        vec![],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "The session did not open", WAIT);
    assert!(!screen(&driver).contains("❯ Do the job"));
    driver.press("ctrl+r");
    wait_for(&mut driver, "Restart the agent?", WAIT);
    answer(&mut driver, "y");
    wait_for(&mut driver, "Job done.", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    assert_eq!(screen(&driver).matches("❯ Do the job").count(), 1);
    assert_eq!(ends(&told), [cornacai::Ended::Stopped("end_turn".into())]);
}

/// The agent exits during the host's turn: the host is told, with what
/// the agent had said. A restart then sends nothing again: the second
/// transcript's quiet step fails on a prompt. A prompt the host answers
/// with while the agent is away is not sent, and the person is told.
#[test]
fn an_agent_that_exits_is_told_to_the_host_and_a_restart_sends_nothing_again() {
    let dir = workspace("host-exit");
    let first = after_initialize(&[
        NEW_S[0],
        NEW_S[1],
        &prompt_of("Do the job"),
        &says("Half way"),
        r#"{"quiet": 200}"#,
        r#"{"close": "output"}"#,
    ]);
    let second = after_initialize(&[NEW_S[0], NEW_S[1], r#"{"quiet": 500}"#]);
    let (options, told) = recording(
        Options::new(Launch::replay(first, Some(WAIT)), &dir)
            .then_replay(second)
            .first_prompt("Do the job"),
        vec![cornacai::Next::Prompt("Go on".into())],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "The agent disconnected during this turn", WAIT);
    wait_for(&mut driver, "The host program's prompt was not sent", WAIT);
    assert!(screen(&driver).contains("the agent is not connected"));
    {
        let told = told.lock().unwrap();
        assert_eq!(told.len(), 1);
        assert!(
            matches!(&told[0].ended, cornacai::Ended::AgentGone(why) if !why.is_empty()),
            "{:?}",
            told[0].ended
        );
        assert_eq!(told[0].last_message, "Half way");
        assert!(told[0].from_host);
    }
    // Once gone, Ctrl+R restarts at once.
    driver.press("ctrl+r");
    wait_for(&mut driver, "Reconnected in a new session", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let text = screen(&driver);
    assert_eq!(text.matches("❯ Do the job").count(), 1, "{text}");
    assert!(!text.contains("❯ Go on"), "{text}");
    assert_eq!(told.lock().unwrap().len(), 1);
}

/// The host answers the first turn with a follow-up, sent to the same
/// session and shown as the host's, and the second by closing the app.
#[test]
fn a_host_answers_a_turn_with_a_follow_up_then_closes_the_app() {
    let dir = workspace("host-follow-up");
    let transcript = after_initialize(&[
        NEW_S[0],
        NEW_S[1],
        &prompt_of("Do the job"),
        &says("Half done."),
        &stops(2, "end_turn"),
        &prompt_of("Not finished: the tests fail."),
        &says("Done now."),
        &stops(3, "end_turn"),
    ]);
    let (options, told) = recording(
        Options::new(Launch::replay(transcript, Some(WAIT)), &dir).first_prompt("Do the job"),
        vec![
            cornacai::Next::Prompt("Not finished: the tests fail.".into()),
            cornacai::Next::Quit,
        ],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Done now.", WAIT);
    let text = screen(&driver);
    assert_eq!(text.matches("From the host program:").count(), 2, "{text}");
    assert!(text.contains("❯ Not finished: the tests fail."), "{text}");
    finish(&mut driver, &handle);
    let start = std::time::Instant::now();
    while !driver.is_done() && start.elapsed() < WAIT {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(driver.is_done(), "the host closed the app");
    let told = told.lock().unwrap();
    let messages: Vec<&str> = told.iter().map(|t| t.last_message.as_str()).collect();
    assert_eq!(messages, ["Half done.", "Done now."]);
    assert!(told.iter().all(|t| t.from_host && t.session_id == "s"));
}

/// The host is told of the person's turns too: one cancelled, with what
/// the agent had said, and not as the host's own.
#[test]
fn a_cancelled_turn_of_the_persons_is_told_to_the_host() {
    let dir = workspace("host-cancel");
    let (options, told) = recording(replay("cancel.jsonl", &dir), vec![]);
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Do it");
    wait_for(&mut driver, "Working on it", WAIT);
    driver.press("escape");
    wait_for(&mut driver, "The turn was cancelled.", WAIT);
    finish(&mut driver, &handle);
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].ended, cornacai::Ended::Stopped("cancelled".into()));
    assert_eq!(told[0].last_message, "Working on it");
    assert!(!told[0].from_host);
    assert_eq!(told[0].session_id, "sess_c");
}

/// A prompt the agent refuses with an error is told as failed, with the
/// agent's words, and with no message.
#[test]
fn a_failed_turn_is_told_to_the_host_with_why() {
    let dir = workspace("host-failed");
    let transcript = after_initialize(&[
        NEW_S[0],
        NEW_S[1],
        &prompt_of("Do the job"),
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "error": {"code": -32603, "message": "Out of credit"}}}"#,
    ]);
    let (options, told) = recording(
        Options::new(Launch::replay(transcript, Some(WAIT)), &dir).first_prompt("Do the job"),
        vec![],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "The prompt failed", WAIT);
    finish(&mut driver, &handle);
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert!(
        matches!(&told[0].ended, cornacai::Ended::Failed(why) if why.contains("Out of credit")),
        "{:?}",
        told[0].ended
    );
    assert_eq!(told[0].last_message, "");
}

/// The starting mode is set before the first prompt goes: the transcript
/// takes `session/set_mode` first, then the prompt.
#[test]
fn a_hosts_starting_mode_is_set_before_its_first_prompt_goes() {
    let dir = workspace("host-mode");
    let transcript = after_initialize(&[
        NEW_WITH_MODES[0],
        NEW_WITH_MODES[1],
        r#"{"client": {"method": "session/set_mode", "params": {"sessionId": "s", "modeId": "ask"}}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {}}}"#,
        &prompt_of("Do the job"),
        &says("Job done."),
        &stops(3, "end_turn"),
    ]);
    let options = Options::new(Launch::replay(transcript, Some(WAIT)), &dir)
        .start_mode("ask")
        .first_prompt("Do the job");
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Job done.", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let text = screen(&driver);
    assert!(
        text.contains("The host program started this session in Ask first mode."),
        "{text}"
    );
    assert!(text.contains("mode Ask first"), "{text}");
}

/// The agent refuses the starting mode: the first prompt is not sent (the
/// quiet step fails on one), the person is told why, and the session
/// stays in the agent's mode for the person to use.
#[test]
fn a_starting_mode_the_agent_refuses_keeps_the_hosts_prompt_back() {
    let dir = workspace("host-mode-refused");
    let transcript = after_initialize(&[
        NEW_WITH_MODES[0],
        NEW_WITH_MODES[1],
        r#"{"client": {"method": "session/set_mode", "params": {"sessionId": "s", "modeId": "ask"}}}"#,
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "error": {"code": -32603, "message": "Ask mode is switched off"}}}"#,
        r#"{"quiet": 400}"#,
    ]);
    let (options, told) = recording(
        Options::new(Launch::replay(transcript, Some(WAIT)), &dir)
            .start_mode("ask")
            .first_prompt("Do the job"),
        vec![],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(
        &mut driver,
        "The host program's starting mode could not be set",
        WAIT,
    );
    finish(&mut driver, &handle);
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("Ask mode is switched off"), "{text}");
    assert!(text.contains("Its prompt was not sent."), "{text}");
    assert!(!text.contains("❯ Do the job"), "{text}");
    assert!(text.contains("mode Auto"), "{text}");
    assert!(told.lock().unwrap().is_empty());
}

/// A starting mode the agent does not offer is not asked for at all: the
/// quiet step fails on a `session/set_mode` as on a prompt.
#[test]
fn a_starting_mode_the_agent_does_not_offer_keeps_the_hosts_prompt_back() {
    let dir = workspace("host-mode-missing");
    let transcript = after_initialize(&[NEW_WITH_MODES[0], NEW_WITH_MODES[1], r#"{"quiet": 400}"#]);
    let options = Options::new(Launch::replay(transcript, Some(WAIT)), &dir)
        .start_mode("careful")
        .first_prompt("Do the job");
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "this agent does not offer a mode", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("`careful`"), "{text}");
    assert!(!text.contains("❯ Do the job"), "{text}");
}

/// The person sends a prompt while the starting mode is still being set:
/// the host's first prompt waits for that turn, then goes.
#[test]
fn a_hosts_first_prompt_goes_after_a_turn_the_person_started_meanwhile() {
    let dir = workspace("host-mode-meanwhile");
    let transcript = after_initialize(&[
        NEW_WITH_MODES[0],
        NEW_WITH_MODES[1],
        r#"{"client": {"method": "session/set_mode", "params": {"sessionId": "s", "modeId": "ask"}}}"#,
        &prompt_of("Mine first"),
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {}}}"#,
        r#"{"quiet": 300}"#,
        &says("Yours is done."),
        &stops(3, "end_turn"),
        &prompt_of("Do the job"),
        &says("Job done."),
        &stops(4, "end_turn"),
    ]);
    let (options, told) = recording(
        Options::new(Launch::replay(transcript, Some(WAIT)), &dir)
            .start_mode("ask")
            .first_prompt("Do the job"),
        vec![],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "mode Auto", WAIT);
    send(&mut driver, "Mine first");
    wait_for(&mut driver, "Job done.", WAIT);
    finish(&mut driver, &handle);
    driver.settle();
    let told = told.lock().unwrap();
    let from_host: Vec<bool> = told.iter().map(|t| t.from_host).collect();
    assert_eq!(from_host, [false, true]);
}

/// A tab closed during its turn gets no follow-up of the host's: its
/// answer could not be shown. The host is still told how the turn ended,
/// and the transcript's quiet step fails on a prompt.
#[test]
fn a_host_sends_no_follow_up_to_a_tab_that_was_closed() {
    let dir = workspace("host-closed-tab");
    let transcript = after_initialize(&[
        NEW_S[0],
        r#"{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "first"}}}"#,
        NEW_S[0],
        r#"{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s"}}}"#,
        &prompt_of("Long job"),
        r#"{"client": {"method": "session/cancel"}}"#,
        &stops(3, "cancelled"),
        r#"{"quiet": 400}"#,
    ]);
    let (options, told) = recording(
        Options::new(Launch::replay(transcript, Some(WAIT)), &dir),
        vec![cornacai::Next::Prompt("Go on".into())],
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+n");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Long job");
    wait_for(&mut driver, "the agent is working", WAIT);
    driver.press("alt+w");
    wait_for(&mut driver, "Close this tab?", WAIT);
    answer(&mut driver, "y");
    finish(&mut driver, &handle);
    driver.settle();
    assert_eq!(ends(&told), [cornacai::Ended::Stopped("cancelled".into())]);
}

/// A prompt that needs a sign-in the agent offers no way to do, or the
/// person declines, has failed: the host is told so, once.
#[test]
fn a_sign_in_that_does_not_happen_is_told_to_the_host() {
    for (name, methods, declines) in [
        ("none", "[]", false),
        (
            "declined",
            r#"[{"id": "key", "name": "Use an API key"}]"#,
            true,
        ),
    ] {
        let dir = workspace(&format!("host-signin-{name}"));
        let init = format!(
            r#"{{"agent": {{"jsonrpc": "2.0", "id": 0, "result": {{"protocolVersion": 1, "authMethods": {methods}}}}}}}"#
        );
        let transcript = Transcript::parse(
            &[
                r#"{"client": {"method": "initialize"}}"#,
                &init,
                NEW_S[0],
                NEW_S[1],
                &prompt_of("Do the job"),
                r#"{"agent": {"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "Authentication required"}}}"#,
                r#"{"quiet": 300}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let (options, told) = recording(
            Options::new(Launch::replay(transcript, Some(WAIT)), &dir).first_prompt("Do the job"),
            vec![],
        );
        let (mut driver, handle) = start_with(options);
        if declines {
            wait_for(&mut driver, "The agent asks you to sign in", WAIT);
            assert!(told.lock().unwrap().is_empty(), "the turn has not ended");
            answer(&mut driver, "esc");
            wait_for(&mut driver, "Not signed in.", WAIT);
        } else {
            wait_for(&mut driver, "The agent needs you to sign in first.", WAIT);
        }
        finish(&mut driver, &handle);
        driver.settle();
        let told = told.lock().unwrap();
        assert_eq!(told.len(), 1, "{name}");
        assert!(told[0].from_host);
        assert!(
            matches!(&told[0].ended, cornacai::Ended::Failed(why) if why.contains("sign-in")),
            "{name}: {:?}",
            told[0].ended
        );
    }
}
