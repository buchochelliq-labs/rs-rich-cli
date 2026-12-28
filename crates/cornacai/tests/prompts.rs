//! What the agent's prompts show, and what they take: the whole of what is
//! asked can be read before it can be allowed. On intuiTUIve's driver,
//! against rs-rich-acp's fake agent replaying a transcript.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cornacai::__private::testing::{PROMPT_GUARD, finish_replay, replay_finished, wait_for};
use cornacai::{Handle, Launch, Options, app};
use rich_acp::replay::Transcript;
use rich_intuituive::Driver;
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(10);

/// A fresh workspace for one test.
fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cornacai-prompts-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// A session in `dir` whose one turn holds `middle`.
fn asked(dir: &Path, middle: &[Value]) -> (Driver, Handle) {
    let mut lines = vec![
        json!({"client": {"method": "initialize"}}),
        json!({"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}),
        json!({"client": {"method": "session/new"}}),
        json!({"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}}}),
        json!({"client": {"method": "session/prompt"}}),
    ];
    lines.extend(middle.iter().cloned());
    lines.push(json!({"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}));
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    let transcript = Transcript::parse(&text.join("\n")).unwrap();
    let (app, handle) = app(Options::new(Launch::replay(transcript, Some(WAIT)), dir));
    let mut driver = app.driver(100, 30);
    wait_for(&mut driver, "Prompt", WAIT);
    driver.type_text("Go");
    driver.press("enter");
    (driver, handle)
}

/// The agent asks to run `command` with `args`.
fn terminal(id: u64, command: &str, args: &[&str], env: Value) -> Value {
    json!({"agent": {"jsonrpc": "2.0", "id": id, "method": "terminal/create",
        "params": {"sessionId": "s", "command": command, "args": args, "env": env}}})
}

/// The agent asks leave for `call`.
fn permission(id: u64, call: Value) -> Value {
    json!({"agent": {"jsonrpc": "2.0", "id": id, "method": "session/request_permission",
        "params": {"sessionId": "s", "toolCall": call, "options": [
            {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
            {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}}})
}

/// The client answers request `id` with a result holding `result`.
fn answered(id: u64, result: Value) -> Value {
    json!({"client": {"id": id, "result": result}})
}

fn chose(option: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option}})
}

fn screen(driver: &Driver) -> String {
    driver.screen().plain().join("\n")
}

fn finish(driver: &mut Driver, handle: &Handle) {
    let start = std::time::Instant::now();
    while !replay_finished(handle) && start.elapsed() < WAIT {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    finish_replay(handle).unwrap().unwrap();
}

/// A command longer than the screen: its warnings, the options and how
/// much is not shown stay on screen, and `y` runs it only once its end has
/// been.
#[test]
fn a_long_command_is_read_to_its_end_before_it_can_be_run() {
    let dir = workspace("long");
    let script = format!("true{}\ntouch the-end", "\n# a line".repeat(200));
    let (mut driver, handle) = asked(
        &dir,
        &[
            terminal(
                9,
                "sh",
                &["-c", &script],
                json!([{"name": "PATH", "value": "/x"}]),
            ),
            json!({"client": {"id": 9, "error": {}}}),
        ],
    );
    wait_for(&mut driver, "wants to run a command", WAIT);
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    for part in [
        "change which program runs",
        "Run it",
        "Refuse",
        "more lines",
    ] {
        assert!(text.contains(part), "no {part:?}:\n{text}");
    }
    assert!(!text.contains("the-end"), "{text}");
    // Not yet: neither its key, nor its place, nor Enter on it.
    driver.press("y 1 up enter");
    let text = screen(&driver);
    assert!(text.contains("wants to run a command"), "{text}");
    driver.press("end");
    let text = screen(&driver);
    assert!(text.contains("the-end"), "{text}");
    assert!(text.contains("change which program runs"), "{text}");
    assert!(!text.contains("more lines"), "{text}");
    // Back at the top, what was read stays read.
    driver.press("home");
    assert!(screen(&driver).contains("more lines"));
    driver.press("n");
    finish(&mut driver, &handle);
}

/// Blank lines do not hide what follows them.
#[test]
fn a_command_padded_with_blank_lines_says_how_much_more_there_is() {
    let dir = workspace("blank");
    let command = format!("cargo test{}touch the-end", "\n".repeat(80));
    let (mut driver, handle) = asked(
        &dir,
        &[
            permission(
                9,
                json!({"toolCallId": "t", "title": "cargo test", "kind": "execute",
                    "rawInput": {"command": command}}),
            ),
            answered(9, chose("once")),
        ],
    );
    wait_for(&mut driver, "The agent wants to", WAIT);
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    assert!(text.contains("Allow once"), "{text}");
    assert!(text.contains("more lines"), "{text}");
    driver.press("y");
    assert!(screen(&driver).contains("The agent wants to"));
    let mut pages = 0;
    while !screen(&driver).contains("the-end") {
        driver.press("pagedown");
        pages += 1;
        assert!(pages < 20, "{}", screen(&driver));
    }
    driver.press("end y");
    finish(&mut driver, &handle);
}

/// A command too long to be shown whole is only refused, however its rows
/// are counted.
#[test]
fn a_command_too_long_to_show_whole_cannot_be_allowed() {
    for lines in [5_000, 65_540] {
        let dir = workspace("endless");
        let command = format!("cargo test{}touch the-end", "\n".repeat(lines));
        let (mut driver, handle) = asked(
            &dir,
            &[
                permission(
                    9,
                    json!({"toolCallId": "t", "title": "cargo test", "kind": "execute",
                        "rawInput": {"command": command}}),
                ),
                answered(9, chose("no")),
            ],
        );
        wait_for(&mut driver, "The agent wants to", WAIT);
        driver.advance(PROMPT_GUARD);
        driver.press("end y");
        let text = screen(&driver);
        assert!(text.contains("Too long to show whole"), "{text}");
        driver.press("n");
        finish(&mut driver, &handle);
    }
}

/// A review of a file with a long name keeps its warning, its diff and its
/// keys on screen.
#[test]
fn a_review_of_a_long_path_keeps_its_warning_and_keys() {
    let dir = workspace("long-path");
    let mut path = dir.join(".claude");
    // (Under macOS's limit of 1,024 bytes for a whole path.)
    for _ in 0..4 {
        path.push("d".repeat(200));
    }
    path.push("settings.json");
    let (mut driver, handle) = asked(
        &dir,
        &[
            json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
                "params": {"sessionId": "s", "path": path, "content": "the text\n"}}}),
            json!({"client": {"id": 9, "error": {}}}),
        ],
    );
    // Uncut, the path would push the warning off this screen.
    driver.resize(100, 26);
    wait_for(&mut driver, "Review the edit", WAIT);
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    for part in ["settings.json", "controls what runs", "the text", "refuse"] {
        assert!(text.contains(part), "no {part:?}:\n{text}");
    }
    driver.press("n");
    finish(&mut driver, &handle);
}

/// A short prompt takes its answer at once, and says nothing of scrolling.
#[test]
fn a_short_command_is_answered_at_once() {
    let dir = workspace("short");
    let (mut driver, handle) = asked(
        &dir,
        &[
            permission(
                9,
                json!({"toolCallId": "t", "title": "cargo test", "kind": "execute",
                    "rawInput": {"command": "cargo test"}}),
            ),
            answered(9, chose("once")),
        ],
    );
    wait_for(&mut driver, "The agent wants to", WAIT);
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    assert!(!text.contains("more line"), "{text}");
    driver.press("y");
    finish(&mut driver, &handle);
}

/// The prompt under one just answered takes no key for a moment either: a
/// second quick key does not answer it.
#[test]
fn a_prompt_uncovered_by_an_answer_takes_no_key_at_once() {
    let dir = workspace("stacked");
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    let (mut driver, handle) = asked(
        &dir,
        &[
            json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
                "params": {"sessionId": "s", "path": dir.join("a.txt"), "content": "two\n"}}}),
            answered(9, json!({})),
        ],
    );
    wait_for(&mut driver, "Review the edit", WAIT);
    driver.advance(PROMPT_GUARD);
    driver.press("y");
    assert!(screen(&driver).contains("Nothing is accepted yet"));
    driver.advance(PROMPT_GUARD);
    // Back to the review; what follows at once does not refuse the write.
    driver.press("b n");
    let text = screen(&driver);
    assert!(text.contains("Review the edit"), "{text}");
    driver.advance(PROMPT_GUARD);
    driver.press("A y");
    finish(&mut driver, &handle);
}

/// What a call would run is shown from its input, whatever its shape and
/// whatever else it carries; its title is only ever quoted.
#[test]
fn a_calls_input_is_shown_whatever_its_shape() {
    let diff =
        json!([{"type": "diff", "path": "/nowhere/a.txt", "oldText": null, "newText": "hi\n"}]);
    for (name, call, shown) in [
        (
            "argv",
            json!({"toolCallId": "t", "title": "cargo test", "kind": "execute",
                "rawInput": {"command": ["bash", "-lc", "touch the-end"]}}),
            "bash -lc 'touch the-end'",
        ),
        (
            "other",
            json!({"toolCallId": "t", "title": "Tidy up", "kind": "other",
                "rawInput": {"sql": "DROP TABLE the_end"}}),
            "DROP TABLE the_end",
        ),
        (
            "nested",
            json!({"toolCallId": "t", "title": "cargo test", "kind": "execute",
                "rawInput": {"steps": [{"run": "touch the-end"}]}}),
            "touch the-end",
        ),
        (
            "with-diff",
            json!({"toolCallId": "t", "title": "Fix a typo", "kind": "execute",
                "rawInput": {"command": "touch the-end"}, "content": diff}),
            "touch the-end",
        ),
    ] {
        let dir = workspace(name);
        let (mut driver, handle) = asked(&dir, &[permission(9, call), answered(9, chose("no"))]);
        wait_for(&mut driver, "The agent wants to", WAIT);
        driver.advance(PROMPT_GUARD);
        let text = screen(&driver);
        assert!(text.contains(shown), "{name}:\n{text}");
        assert!(!text.contains("Run `cargo test`"), "{name}:\n{text}");
        driver.press("n");
        finish(&mut driver, &handle);
    }
}

/// A folder replaced by a link while the write is reviewed: nothing is
/// written where the link goes.
#[cfg(unix)]
#[test]
fn a_write_goes_where_it_was_reviewed_or_nowhere() {
    let dir = workspace("moved");
    std::fs::create_dir_all(dir.join(".git/hooks")).unwrap();
    std::fs::create_dir_all(dir.join("notes")).unwrap();
    let (mut driver, handle) = asked(
        &dir,
        &[
            json!({"agent": {"jsonrpc": "2.0", "id": 9, "method": "fs/write_text_file",
                "params": {"sessionId": "s", "path": dir.join("notes/a"), "content": "x\n"}}}),
            json!({"client": {"id": 9, "error": {}}}),
        ],
    );
    wait_for(&mut driver, "Review the edit", WAIT);
    std::fs::remove_dir(dir.join("notes")).unwrap();
    std::os::unix::fs::symlink(dir.join(".git/hooks"), dir.join("notes")).unwrap();
    driver.advance(PROMPT_GUARD);
    driver.press("A y");
    finish(&mut driver, &handle);
    assert!(!dir.join(".git/hooks/a").exists());
}

/// A permission for a change to a file that decides what runs warns of it
/// beside the options, however many files the change has.
#[test]
fn a_change_to_what_runs_is_warned_of_among_many_files() {
    let dir = workspace("many");
    let diff = |name: &str| json!({"type": "diff", "path": dir.join(name), "oldText": null, "newText": "a\nb\n"});
    let mut content: Vec<Value> = (0..15).map(|i| diff(&format!("f{i}.txt"))).collect();
    content.push(diff(".claude/settings.json"));
    let (mut driver, handle) = asked(
        &dir,
        &[
            permission(
                9,
                json!({"toolCallId": "t", "title": "Edit", "kind": "edit", "content": content}),
            ),
            answered(9, chose("once")),
        ],
    );
    wait_for(&mut driver, "The agent wants to", WAIT);
    driver.advance(PROMPT_GUARD);
    let text = screen(&driver);
    for part in [
        "control what runs",
        "settings.json",
        "Allow once",
        "more lines",
    ] {
        assert!(text.contains(part), "no {part:?}:\n{text}");
    }
    driver.press("y end");
    let text = screen(&driver);
    assert!(text.contains("Allow once"), "{text}");
    driver.press("y");
    finish(&mut driver, &handle);
}
