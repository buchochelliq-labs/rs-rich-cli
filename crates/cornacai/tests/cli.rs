//! The `cornacai` command line's promise (#962 items 19 and 28): its exit
//! codes, and what it prints of the files it keeps, made inert.

use std::process::Command;

fn cornacai() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cornacai"))
}

/// A directory of its own for one test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("cornacai-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn exit_codes_are_zero_one_and_two() {
    let version = cornacai().arg("--version").output().unwrap();
    assert_eq!(version.status.code(), Some(0));
    let line = String::from_utf8(version.stdout).unwrap();
    assert!(line.starts_with("cornacai "), "{line}");
    // A test build says it is one.
    assert_eq!(
        line.contains("(+__fake-agent)"),
        cfg!(feature = "__fake-agent")
    );
    let usage = cornacai().arg("--frobnicate").output().unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("unknown argument"));
    let empty = cornacai().arg("--").output().unwrap();
    assert_eq!(empty.status.code(), Some(2));
    // A workspace that is not there fails before anything starts.
    let dir = scratch("exit");
    let failed = cornacai()
        .args([
            "--cwd",
            &dir.join("missing").display().to_string(),
            "--",
            "true",
        ])
        .env("XDG_CONFIG_HOME", &dir)
        .env("XDG_STATE_HOME", &dir)
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1));
    std::fs::remove_dir_all(&dir).ok();
}

/// `--sessions` prints what an agent named, so it prints it inert: no
/// escape sequence reaches the terminal, and each field stays on its line.
#[test]
fn the_sessions_listed_are_printed_inert() {
    let dir = scratch("sessions");
    let state = dir.join("cornacai");
    std::fs::create_dir_all(&state).unwrap();
    let lines = [
        serde_json::json!({"schema": 1, "id": "sess_ok", "agent": "agent\u{1b}]0;x\u{7}",
            "cwd": "/w", "title": "Fix\u{1b}]52;c;aGk=\u{7} it\nnow\u{202e}", "lastUsed": 1}),
        // An id no version keeps: dropped on reading.
        serde_json::json!({"schema": 1, "id": "s\u{1b}[2J", "agent": "a", "cwd": "/w",
            "lastUsed": 2}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(state.join("sessions.jsonl"), text).unwrap();
    let out = cornacai()
        .arg("--sessions")
        .env("XDG_STATE_HOME", &dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let printed = String::from_utf8(out.stdout).unwrap();
    assert!(printed.contains("sess_ok"), "{printed}");
    assert!(!printed.contains('\u{1b}'), "{printed:?}");
    assert!(!printed.contains('\u{7}'), "{printed:?}");
    assert!(!printed.contains('\u{202e}'), "{printed:?}");
    assert!(!printed.contains("[2J"), "{printed:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A relative XDG directory is ignored, as the XDG specification says.
#[cfg(unix)]
#[test]
fn a_relative_state_directory_is_not_used() {
    let dir = scratch("relative");
    let out = cornacai()
        .arg("--sessions")
        .current_dir(&dir)
        .env("XDG_STATE_HOME", "state")
        .env("HOME", &dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(!dir.join("state").exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// `--prompt-file` is read before anything starts: a file that is not
/// there, or holds nothing, fails with exit code 1 and says which file; a
/// missing value is a usage error.
#[test]
fn a_prompt_file_that_cannot_be_used_fails_before_anything_starts() {
    let dir = scratch("prompt-file");
    let run = |file: &std::path::Path| {
        cornacai()
            .args(["--cwd", &dir.display().to_string(), "--prompt-file"])
            .arg(file)
            .args(["--", "true"])
            .env("XDG_CONFIG_HOME", &dir)
            .env("XDG_STATE_HOME", &dir)
            .output()
            .unwrap()
    };
    let missing = run(&dir.join("missing.md"));
    assert_eq!(missing.status.code(), Some(1));
    let said = String::from_utf8_lossy(&missing.stderr).to_string();
    assert!(said.contains("--prompt-file"), "{said}");
    assert!(said.contains("missing.md"), "{said}");
    let empty = dir.join("empty.md");
    std::fs::write(&empty, " \n").unwrap();
    let nothing = run(&empty);
    assert_eq!(nothing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&nothing.stderr).contains("the file is empty"));
    let usage = cornacai().arg("--prompt-file").output().unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("--prompt-file needs a value"));
    std::fs::remove_dir_all(&dir).ok();
}
