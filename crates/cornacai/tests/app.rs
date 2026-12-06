//! Cornacai on intuiTUIve's driver, against rs-rich-acp's fake agent
//! replaying a transcript: no agent, no network, no terminal. Each test
//! also checks that the client sent what the transcript expects.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cornacai::app::{Handle, Launch, Options, app, wait_for};
use cornacai::store::{SessionStore, StoredSession};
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
    Options::new(
        Launch::Replay {
            transcript: fixture(name),
            timeout: Some(WAIT),
        },
        dir,
    )
}

/// A session store beside the workspace `dir`, holding `sess_old`, an
/// earlier session of the replayed agent there.
fn store_with_old_session(dir: &Path) -> SessionStore {
    let store = SessionStore::new(dir.with_extension("state").join("sessions.jsonl"));
    let _ = std::fs::remove_dir_all(dir.with_extension("state"));
    store
        .remember(StoredSession {
            id: "sess_old".into(),
            agent: "replay".into(),
            cwd: dir.to_path_buf(),
            title: "Greeting".into(),
            last_used: 1,
        })
        .unwrap();
    store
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
    while !handle.replay_finished() && start.elapsed() < WAIT {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    handle.finish_replay().unwrap().unwrap();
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
    wait_for(&mut driver, "The agent asks to edit", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("“Editing config.json” (the agent's words)"),
        "{text}"
    );
    assert!(text.contains("file config.json:3"), "{text}");
    assert!(text.contains("1 Allow once"), "{text}");
    assert!(text.contains("2 Always allow edits"), "{text}");
    assert!(text.contains("3 Reject"), "{text}");
    driver.press("2");
    wait_for(&mut driver, "The config is fixed.", WAIT);
    let text = screen(&driver);
    assert!(!text.contains("The agent asks to edit"), "{text}");
    // The tool call's card: done, its output's last line as the summary.
    assert!(text.contains("edit Editing config.json"), "{text}");
    assert!(text.contains("✓"), "{text}");
    assert!(text.contains("Set debug to true."), "{text}");
    finish(&mut driver, &handle);
}

#[test]
fn a_permission_prompt_says_what_will_happen_why_and_what_each_option_means() {
    let dir = workspace("permission-why");
    let (mut driver, handle) = start("permission_why.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Is the fix right?");
    wait_for(&mut driver, "The agent asks to run", WAIT);
    let text = screen(&driver);
    // What will happen leads, in words, with where it runs.
    assert!(
        text.contains("Run `cargo test --all` in the workspace"),
        "{text}"
    );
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
        text.contains("allow it this time; the agent asks again"),
        "{text}"
    );
    assert!(text.contains("usually for this session"), "{text}");
    assert!(text.contains("refuse this time"), "{text}");
    // The technical detail comes after, the command in full.
    let lead = text.find("Run `cargo test --all`").unwrap();
    let detail = text.find("$ cargo test --all").unwrap();
    assert!(lead < detail, "{text}");
    driver.press("1");
    send(&mut driver, "Read the docs");
    // No message before the call: its input's description stands in.
    wait_for(&mut driver, "Fetch https://example.com/guide", WAIT);
    let text = screen(&driver);
    assert!(text.contains("│ The guide names the setting"), "{text}");
    driver.press("escape");
    wait_for(&mut driver, "I will not fetch it.", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn a_change_in_a_permission_prompt_is_shown_as_a_diff_to_accept_or_reject() {
    let dir = workspace("permission-diff");
    let (mut driver, handle) = start("permission_diff.jsonl", &dir);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Tidy the files");
    // The diff, its size in words, and the actions by name.
    wait_for(&mut driver, "Review the change", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("Edit b.txt: 2 lines added, 1 removed"),
        "{text}"
    );
    assert!(text.contains("+ BETA"), "{text}");
    assert!(text.contains("+ gamma"), "{text}");
    assert!(text.contains("- beta"), "{text}");
    assert!(text.contains("y accept the change"), "{text}");
    assert!(text.contains("x or Esc reject it"), "{text}");
    assert!(
        text.contains("accept this change; the agent asks again"),
        "{text}"
    );
    // A hunk key: the change is taken or left whole.
    driver.press("a");
    wait_for(&mut driver, "taken or left whole", WAIT);
    driver.press("y");
    wait_for(&mut driver, "Edit c.txt", WAIT);
    driver.press("x");
    wait_for(&mut driver, "Edit d.txt", WAIT);
    driver.press("2");
    wait_for(&mut driver, "Done tidying.", WAIT);
    let text = screen(&driver);
    // Changes applied without a prompt say why: the mode, or the
    // "always" chosen.
    assert!(
        text.contains("diff a.txt (+1 −1) · applied without asking, in Accept edits mode"),
        "{text}"
    );
    assert!(
        text.contains(
            "diff e.txt (+1 −1) · applied without asking: you chose “Yes, allow all edits during"
        ),
        "{text}"
    );
    // Those asked about say nothing of the kind.
    for asked in ["b.txt", "c.txt", "d.txt"] {
        let line = text
            .lines()
            .find(|l| l.contains(&format!("diff {asked} (")))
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
    wait_for(&mut driver, "mode Manual (Shift+Tab, Alt+M", WAIT);
    let text = screen(&driver);
    assert!(text.contains("Shift+Tab, Alt+M · Plan mode too"), "{text}");
    // The hints row lists the pair as one hint.
    assert!(text.contains("Shift+Tab/Alt+M mode"), "{text}");
    // Shift+Tab: the next mode, once the agent agrees.
    driver.press("shift+tab");
    wait_for(&mut driver, "mode Accept edits", WAIT);
    assert!(screen(&driver).contains("Now in Accept edits mode."));
    // Alt+M: the modes with what each does.
    driver.press("alt+m");
    wait_for(&mut driver, "Create a plan before making changes", WAIT);
    let text = screen(&driver);
    assert!(
        text.contains("● Accept edits · Automatically accept all file edits"),
        "{text}"
    );
    driver.press("down down enter");
    // The agent refuses: a notice, and the mode stays.
    wait_for(&mut driver, "The mode did not change to Plan", WAIT);
    assert!(screen(&driver).contains("Plan mode is busy"));
    assert!(screen(&driver).contains("mode Accept edits"));
    driver.press("alt+m");
    wait_for(&mut driver, "Create a plan before making changes", WAIT);
    driver.press("down down enter");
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
    driver.press("2");
    wait_for(&mut driver, "Starting on step one.", WAIT);
    wait_for(&mut driver, "mode Manual", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn an_edit_is_reviewed_as_a_diff_then_written_or_refused() {
    let dir = workspace("edit");
    std::fs::write(dir.join("hello.txt"), "hello\nworld\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "mine\n").unwrap();
    let mut options = Options::new(
        Launch::Replay {
            transcript: fixture("edit.jsonl"),
            timeout: Some(WAIT),
        },
        &dir,
    );
    options.read = false;
    options.terminal = false;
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
    // Accept every hunk: the last decision writes the file.
    driver.press("A");
    // The second write is refused whole, and the file is left alone.
    wait_for(&mut driver, "The agent wants to change notes.txt", WAIT);
    assert_eq!(
        std::fs::read_to_string(dir.join("hello.txt")).unwrap(),
        "hello\nthere\n"
    );
    driver.press("escape");
    wait_for(&mut driver, "One edit made.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("Wrote hello.txt"), "{text}");
    assert!(text.contains("Rejected the write to notes.txt"), "{text}");
    // The tool call's card, closed: its diff's file as its summary.
    assert!(text.contains("▸ edit Edit hello.txt"), "{text}");
    assert!(text.contains("  diff hello.txt"), "{text}");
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
        Launch::Replay {
            transcript: Transcript::parse(&transcript).unwrap(),
            timeout: Some(WAIT),
        },
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Number the list");
    wait_for(&mut driver, "Review the edit", WAIT);
    // Accept the first hunk, reject the second: the last decision writes.
    driver.press("n a n r");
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
        Launch::Replay {
            transcript: Transcript::parse(&transcript).unwrap(),
            timeout: Some(WAIT),
        },
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Shout");
    wait_for(&mut driver, "Review the edit", WAIT);
    // The user edits the file elsewhere, then accepts the agent's edit.
    std::fs::write(dir.join("a.txt"), "one, edited\n").unwrap();
    driver.press("A y");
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
        Launch::Replay {
            transcript: Transcript::parse(&transcript).unwrap(),
            timeout: Some(WAIT),
        },
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Status");
    wait_for(&mut driver, "The agent wants to run a command", WAIT);
    let text = screen(&driver);
    assert!(text.contains("$ PATH=/tmp/bin git status"), "{text}");
    assert!(text.contains("change which program runs"), "{text}");
    driver.press("n");
    finish(&mut driver, &handle);
}

/// Writing before any hunk is decided writes nothing: no hunk was
/// accepted, so the write is refused and the file is left alone.
#[test]
fn writing_before_deciding_any_hunk_refuses_the_write() {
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
        Launch::Replay {
            transcript: Transcript::parse(&transcript).unwrap(),
            timeout: Some(WAIT),
        },
        &dir,
    ));
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Shout the second line");
    wait_for(&mut driver, "Review the edit", WAIT);
    driver.press("y");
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
    let options = Options::new(
        Launch::Replay {
            transcript,
            timeout: Some(WAIT),
        },
        &dir,
    )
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
    let options = Options::new(
        Launch::Replay {
            transcript,
            timeout: Some(WAIT),
        },
        &dir,
    )
    .shell_command(vec![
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
    driver.press("y");
    // The second command is refused.
    wait_for(&mut driver, "$ rm -rf build", WAIT);
    driver.press("escape");
    finish(&mut driver, &handle);
    driver.settle();
    // Open the card: the command and its output.
    let text = screen(&driver);
    assert!(text.contains("▸ execute Run the tests"), "{text}");
    assert!(text.contains("Refused the command rm -rf build"), "{text}");
    assert!(driver.click_text("execute Run the tests"));
    driver.settle();
    let text = screen(&driver);
    assert!(text.contains("▾ execute Run the tests"), "{text}");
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
    let (mut driver, handle) = start_with(Options::new(
        Launch::Replay {
            transcript,
            timeout: Some(WAIT),
        },
        &dir,
    ));
    wait_for(&mut driver, "demo-agent 1.0", WAIT);
    wait_for(&mut driver, "mode Ask", WAIT);
    driver.type_text("Greet by name in @src/ma");
    wait_for(&mut driver, "src/main.rs", WAIT);
    driver.press("enter");
    driver.type_text("please");
    driver.press("enter");
    wait_for(&mut driver, "Review the edit", WAIT);
    driver.press("A");
    wait_for(&mut driver, "The agent asks to run", WAIT);
    assert!(screen(&driver).contains("$ cargo test"));
    assert!(screen(&driver).contains("│ Now the tests, to check both greetings."));
    driver.press("1");
    wait_for(&mut driver, "and the tests pass.", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1 Greeting by name"), "{text}");
    assert!(text.contains("✓ Run the tests"), "{text}");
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
        .session_store(store.clone())
        .resume("sess_old");
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Reopened", WAIT);
    let text = screen(&driver);
    // The tab keeps the stored title; the replayed history fills it.
    assert!(text.contains("1 Greeting"), "{text}");
    assert!(text.contains("❯ What does main do?"), "{text}");
    assert!(text.contains("It prints a greeting."), "{text}");
    assert!(text.contains("read Read main.rs"), "{text}");
    assert!(text.contains("mode Code"), "{text}");
    send(&mut driver, "And now?");
    wait_for(&mut driver, "Now it greets by name.", WAIT);
    finish(&mut driver, &handle);
    // Used again: the store says so, its title kept.
    let kept = store.get("replay", "sess_old").unwrap();
    assert!(kept.last_used > 1);
    assert_eq!(kept.title, "Greeting");
}

#[test]
fn ctrl_o_lists_the_stored_sessions_and_reopens_one_in_a_tab() {
    let dir = workspace("reopen");
    let store = store_with_old_session(&dir);
    let (mut driver, handle) =
        start_with(replay("reopen.jsonl", &dir).session_store(store.clone()));
    wait_for(&mut driver, "1 Fresh work", WAIT);
    // The new session is kept too, for next time, with the agent's title.
    assert_eq!(store.get("replay", "sess_new").unwrap().title, "Fresh work");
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
        .session_store(store)
        .resume("sess_old");
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "cannot reopen a session", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.press("ctrl+o");
    wait_for(&mut driver, "cannot reopen sessions", WAIT);
    finish(&mut driver, &handle);
}

#[test]
fn signing_in_with_the_agents_method_then_the_failed_step_runs_again() {
    let dir = workspace("signin");
    let (mut driver, handle) = start("signin.jsonl", &dir);
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    let text = screen(&driver);
    assert!(text.contains("1 Log in with the browser"), "{text}");
    assert!(text.contains("Opens a page to sign in"), "{text}");
    assert!(text.contains("2 Use an API key"), "{text}");
    // A terminal sign-in is not offered when there is no command to run it
    // with (a replay has none).
    assert!(!text.contains("Log in from a terminal"), "{text}");
    driver.press("2");
    wait_for(&mut driver, "Signed in with Use an API key.", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    // The prompt fails for want of a sign-in: signing in sends it again.
    send(&mut driver, "Hello");
    wait_for(&mut driver, "The agent asks you to sign in", WAIT);
    driver.press("1");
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
    driver.press("escape");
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
    assert!(text.contains("1 Claude Subscription"), "{text}");
    assert!(text.contains("2 Anthropic Console"), "{text}");
    assert!(text.contains("in this terminal"), "{text}");
    driver.press("1");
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
    driver.press("y");
    finish(&mut driver, &handle);
    driver.settle();
    assert!(driver.click_text("execute Check the terminal"));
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
    let mut driver = app.keymap([("session.new", "ctrl+j")]).driver(110, 30);
    wait_for(&mut driver, "Prompt", WAIT);
    let rows = |driver: &Driver| -> Vec<String> {
        rich_intuituive::testing::styled(driver)
            .lines()
            .map(String::from)
            .collect()
    };
    let shown = rows(&driver);
    assert_eq!(
        shown[0],
        "[reverse] 1 Session 1 [/]  [dim]·[/] [bold]the agent[/]"
    );
    assert_eq!(
        shown[29],
        "[dim]Enter send · Alt+Enter line · Ctrl+J new · Ctrl+O reopen · Alt+N/P tab · \
         Ctrl+T shell · F2 log · Ctrl+Q quit[/]"
    );
    driver.press("ctrl+j");
    wait_for(&mut driver, "2 Session 2", WAIT);
    wait_for(&mut driver, "Prompt", WAIT);
    assert_eq!(
        rows(&driver)[0],
        " 1 Session 1 [reverse] 2 Session 2 [/]  [dim]·[/] [bold]the agent[/]"
    );
    send(&mut driver, "Second");
    wait_for(&mut driver, "Answer from two.", WAIT);
    // A click on the first tab selects it, and the prompt keeps the keys.
    assert!(driver.click_text("1 Session 1"));
    driver.settle();
    assert!(!screen(&driver).contains("Answer from two."));
    assert!(rows(&driver)[0].starts_with("[reverse] 1 Session 1 [/]"));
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
    // No second prompt starts: the draft stays (and the transcript's
    // quiet step would fail on one).
    send(&mut driver, "And now?");
    wait_for(&mut driver, "The turn is still ending", WAIT);
    assert!(screen(&driver).contains("And now?"));
    // Restarting asks first, and says what it affects.
    driver.press("ctrl+r");
    wait_for(&mut driver, "Restart the agent?", WAIT);
    let text = screen(&driver);
    assert!(text.contains("this tab uses it"), "{text}");
    assert!(text.contains("(cancelling: interrupted)"), "{text}");
    assert!(text.contains("Each tab's session is reopened"), "{text}");
    driver.press("y");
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
    // The draft kept through it all is sent to the reopened session.
    driver.press("enter");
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
    wait_for(&mut driver, "1 Allow once", WAIT);
    wait_for(&mut driver, "This no longer asks anything", WAIT);
    assert!(screen(&driver).contains("the agent disconnected"));
    // Choosing sends nothing (the transcript is over); Esc closes it.
    driver.press("1");
    driver.settle();
    assert!(!screen(&driver).contains("1 Allow once"));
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
    driver.press("y");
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
        "↑ reading back · Alt+L returns to the latest",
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
    wait_for(&mut driver, "▶ execute Slow tests", WAIT);
    let top = |driver: &Driver| {
        driver
            .screen()
            .plain()
            .iter()
            .skip(1)
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_default()
    };
    assert!(top(&driver).contains("Slow tests"), "{}", screen(&driver));
    // The rest arrives: the call finishes, new entries are counted, and
    // the view and the selection stay where they were.
    wait_for(&mut driver, "↓ 4 new entries below", WAIT);
    wait_for(&mut driver, "slow finished", WAIT);
    let text = screen(&driver);
    assert!(top(&driver).contains("▶ execute Slow tests"), "{text}");
    assert!(!text.contains("Batch two."), "{text}");
    // Alt+L follows the end again.
    driver.press("alt+l");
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
    let options = Options::new(
        Launch::Replay {
            transcript,
            timeout: Some(WAIT),
        },
        &dir,
    );
    let (mut driver, handle) = start_with(options);
    wait_for(&mut driver, "Prompt", WAIT);
    send(&mut driver, "Read everything");
    wait_for(&mut driver, "Call 2500", Duration::from_secs(30));
    assert!(screen(&driver).contains("result 2500"));
    finish(&mut driver, &handle);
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
    // Enter while busy does not queue: it says how to.
    send(&mut driver, "B");
    wait_for(&mut driver, "Alt+Q queues this prompt", WAIT);
    driver.press("alt+q");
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
