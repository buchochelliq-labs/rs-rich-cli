//! The command-line contract (#964, `docs/cli-contract.md`): with
//! `--report json` every run ends with exactly one envelope on standard
//! error, valid against `schemas/cli/report.schema.json`, and exits with
//! its class's code; and every row of the exit-code table.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rich"));
    for name in ["NO_COLOR", "CI", "RICH_PLUGIN_DIR", "RICH_MARKETPLACE"] {
        command.env_remove(name);
    }
    command.env("COLUMNS", "80");
    command
}

/// A fixture directory for one test, with the files the cases read.
fn fixtures(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rich-contract-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: &[(&str, &str)] = &[
        ("a.md", "# Hi\n\ntext\n"),
        ("a.txt", "a\nb\n"),
        ("b.txt", "a\nc\n"),
        ("data.json", "{\"a\": 1}\n"),
        ("bad.json", "{\"a\":\n"),
        ("data.csv", "x,y\n1,2\n3,4\n"),
        ("x.mmd", "graph TD\nA-->B\n"),
        ("g.dot", "digraph { a -> b }\n"),
        ("s.json", "{\"type\": \"object\"}\n"),
        ("nums.txt", "1 2 3 4\n"),
        ("e.jsonl", "{\"level\": \"info\", \"msg\": \"hi\"}\n"),
        ("bad.toml", "version = \"nope\"\n"),
        ("base.json", &bench(100.0)),
        ("new.json", &bench(200.0)),
    ];
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

/// A `rich bench` run whose one measurement takes `ns`.
fn bench(ns: f64) -> String {
    serde_json::json!({
        "schema_version": 1, "created": "2026-01-01T00:00:00Z", "host": null,
        "measurements": [{"name": "table/80", "samples": 50, "mean": ns, "median": ns,
            "stddev": ns * 0.01, "p95": ns, "min": ns, "max": ns, "unit": "ns"}]
    })
    .to_string()
}

fn run_in(dir: &Path, args: &[&str]) -> Output {
    bin()
        .args(args)
        .current_dir(dir)
        .env("RICH_PLUGIN_DIR", dir.join("plugins"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

/// The schema's required fields, read from the file the page links to.
fn required_fields() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/cli/report.schema.json");
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap().to_string())
        .collect()
}

/// Standard error as exactly one envelope, checked against the schema's
/// rules. An interactive command's prompt may come before it (the one
/// exception the page names).
fn envelope(stderr: &[u8], interactive: bool) -> Value {
    let text = String::from_utf8(stderr.to_vec()).expect("stderr is UTF-8");
    let json = if interactive {
        let at = text
            .rfind("{\"schema_version\"")
            .unwrap_or_else(|| panic!("no envelope in {text:?}"));
        &text[at..]
    } else {
        &text
    };
    assert_eq!(
        json.trim_end().lines().count(),
        1,
        "stderr is not one line of JSON: {text:?}"
    );
    let value: Value =
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: stderr {text:?}"));
    for field in required_fields() {
        assert!(value.get(&field).is_some(), "no {field}: {value}");
    }
    assert_eq!(value["schema_version"], 1);
    let ok = value["ok"].as_bool().expect("ok is a boolean");
    assert!(
        value["code"].is_string() && value["command"].is_string(),
        "{value}"
    );
    assert!(value["exit_code"].is_u64(), "{value}");
    assert!(value["result"].is_object(), "{value}");
    if ok {
        assert_eq!(value["code"], "success", "{value}");
        assert_eq!(value["exit_code"], 0, "{value}");
    } else {
        assert!(value["message"].is_string(), "{value}");
        assert_eq!(value["error"]["message"], value["message"], "{value}");
    }
    if let Some(notices) = value.get("notices") {
        for notice in notices.as_array().expect("notices is an array") {
            assert!(
                notice["level"] == "note" || notice["level"] == "warning",
                "{value}"
            );
            assert!(notice["message"].is_string(), "{value}");
        }
    }
    if let Some(experimental) = value.get("experimental") {
        assert_eq!(experimental, true, "{value}");
    }
    value
}

/// `(arguments, exit code, command path, experimental)`.
const CASES: &[(&[&str], u8, &str, bool)] = &[
    // The root render and rich-cli's modes.
    (&["-p", "hi"], 0, "", false),
    (&["-p", "--width=20", "hi"], 0, "", false),
    (&["markdown", "a.md"], 0, "markdown", false),
    (&["md", "missing.md"], 3, "markdown", false),
    (&["json", "data.json"], 0, "json", false),
    (&["json", "bad.json"], 4, "json", false),
    (&["csv", "data.csv"], 0, "csv", false),
    (&["--csv", "--infer", "data.csv"], 0, "", true),
    (&["rule", "t"], 0, "rule", false),
    (&["--bogus"], 2, "", false),
    (&["--pager=yes", "a.md"], 2, "", false),
    (&["missing.md"], 3, "", false),
    // Our commands.
    (&["jsonl", "e.jsonl"], 0, "jsonl", false),
    (&["log", "e.jsonl"], 0, "log", false),
    (&["inspect", "data.json"], 0, "inspect", false),
    (&["view", "a.md"], 0, "view", false),
    (&["hex", "a.md"], 0, "hex", false),
    (&["unicode", "a.txt"], 0, "unicode", false),
    (&["env"], 0, "env", false),
    (&["diff", "a.txt", "b.txt"], 0, "diff", false),
    (&["ansi", "explain", "a.txt"], 0, "ansi", false),
    (&["schema", "s.json"], 0, "schema", false),
    (&["schema", "--er", "missing.sql"], 3, "schema", true),
    (&["chart", "nums.txt"], 0, "chart", false),
    (&["mermaid", "x.mmd"], 0, "mermaid", true),
    (&["x.mmd"], 0, "", true),
    (&["dot", "g.dot"], 0, "dot", true),
    (&["profile", "data.csv"], 0, "profile", true),
    (&["deps", "--graph", "nope/Cargo.toml"], 3, "deps", true),
    (&["config", "show"], 0, "config show", false),
    (
        &["config", "validate", "--config", "bad.toml"],
        2,
        "config validate",
        false,
    ),
    (&["doctor"], 0, "doctor", false),
    (&["doctor", "--bogus"], 2, "doctor", false),
    (&["plugins"], 0, "plugins", false),
    (&["plugins", "info", "nope"], 2, "plugins info", false),
    (&["plugin", "list"], 0, "plugin list", false),
    (&["plugin", "bogus"], 2, "plugin", false),
    (&["docs", "markdown"], 0, "docs markdown", false),
    (&["docs", "bogus"], 2, "docs", false),
    (&["completions", "bash"], 0, "completions", false),
    (&["completions", "nosuch"], 2, "completions", false),
    (
        &[
            "bench",
            "compare",
            "base.json",
            "new.json",
            "--threshold",
            "10",
        ],
        5,
        "bench compare",
        false,
    ),
    (&["banner", "Hi"], 0, "banner", false),
    (&["banner", "--bogus"], 2, "banner", false),
    (
        &["shell", "status", "--exit", "0"],
        0,
        "shell status",
        false,
    ),
    (&["shell", "bogus"], 2, "shell", false),
    (&["micro", "list"], 0, "micro list", false),
    (&["micro", "bogus"], 2, "micro", false),
    (&["console", "--bogus"], 2, "console", false),
    (&["record", "--bogus"], 2, "record", false),
    (&["record", "missing.tape"], 3, "record", false),
    (&["--batch", "a.md", "a.txt"], 0, "", false),
    (&["--batch", "a.md", "missing.md"], 3, "", false),
];

/// Whether this build has the command `args` runs.
fn built(args: &[&str]) -> bool {
    match args.first().copied().unwrap_or_default() {
        "banner" | "micro" => cfg!(feature = "art"),
        "mermaid" | "x.mmd" => cfg!(feature = "mermaid"),
        "record" => cfg!(feature = "record"),
        "deps" => !cfg!(windows),
        _ => true,
    }
}

#[test]
fn every_command_writes_exactly_one_envelope_with_its_class() {
    let dir = fixtures("envelopes");
    let mut failures = Vec::new();
    for (args, code, command, experimental) in CASES {
        if !built(args) {
            continue;
        }
        let mut full = vec!["--report", "json"];
        full.extend_from_slice(args);
        let output = run_in(&dir, &full);
        let status = output.status.code();
        if status != Some(i32::from(*code)) {
            failures.push(format!(
                "{args:?}: exit {status:?}, want {code}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
            continue;
        }
        let value = envelope(&output.stderr, false);
        assert_eq!(value["exit_code"], *code, "{args:?}: {value}");
        assert_eq!(value["ok"], *code == 0, "{args:?}: {value}");
        assert_eq!(value["command"], *command, "{args:?}: {value}");
        assert_eq!(
            value.get("experimental").is_some(),
            *experimental,
            "{args:?}: {value}"
        );
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn help_and_version_write_no_envelope() {
    let dir = fixtures("help");
    for args in [
        &["--report", "json", "--help"][..],
        &["--report", "json", "--version"],
        &["--report", "json", "plugin", "--help"],
        &["--report", "json", "spin", "-h"],
    ] {
        let output = run_in(&dir, args);
        assert!(output.status.success(), "{args:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {:?}", output.stderr);
    }
}

#[test]
fn the_machine_json_alias_and_inline_values_are_the_same_report() {
    let dir = fixtures("alias");
    for args in [
        &["--machine-json", "doctor"][..],
        &["--report=json", "doctor"],
        &["doctor", "--machine-json"],
    ] {
        let output = run_in(&dir, args);
        assert!(output.status.success(), "{args:?}");
        let value = envelope(&output.stderr, false);
        assert_eq!(value["command"], "doctor");
        // The diagnostic document stays on stdout.
        let document: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(document.get("features").is_some(), "{args:?}");
    }
    // A flag the tokenizer refuses still reports as JSON when asked
    // inline, as with the split spelling.
    for args in [
        &["--report=json", "--pager=yes", "a.md"][..],
        &["--report", "json", "--pager=yes", "a.md"],
    ] {
        let output = run_in(&dir, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        let value = envelope(&output.stderr, false);
        assert_eq!(value["code"], "usage", "{args:?}: {value}");
    }
    // `rich plugins` takes `--report human` too.
    let output = run_in(&dir, &["plugins", "--report", "human"]);
    assert!(output.status.success(), "{:?}", output.stderr);
}

#[test]
fn warnings_are_notices_not_raw_lines() {
    let dir = fixtures("notices");
    std::fs::write(dir.join("rich.toml"), "[defaults]\nno_such_key = 1\n").unwrap();
    let output = run_in(&dir, &["--report", "json", "-p", "hi"]);
    assert!(output.status.success());
    let value = envelope(&output.stderr, false);
    let notices = value["notices"].as_array().expect("a notice");
    assert!(
        notices
            .iter()
            .any(|n| n["level"] == "warning"
                && n["message"].as_str().unwrap().contains("no_such_key")),
        "{value}"
    );
    // Without --report json, the same warning is a `rich: warning:` line.
    let output = run_in(&dir, &["-p", "hi"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("rich: warning: "), "{stderr}");
}

#[cfg(feature = "interact")]
#[test]
fn interactive_commands_report_their_cancel_and_failure() {
    let dir = fixtures("interactive");
    // An answer of no on a line prompt: cancelled, exit 1.
    let mut child = bin()
        .args(["--report", "json", "confirm", "Go on?"])
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(b"n\n").unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let value = envelope(&output.stderr, true);
    assert_eq!(value["code"], "cancelled");
    assert_eq!(value["command"], "confirm");
    // No terminal and no default: exit 3.
    let output = run_in(&dir, &["--report", "json", "input"]);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(envelope(&output.stderr, true)["code"], "input");
}

/// S1: a file name with a C1 control (U+009B, the 8-bit CSI) reaches the
/// batch report escaped, never as its raw bytes.
#[cfg(unix)]
#[test]
fn the_envelope_escapes_c1_controls() {
    let dir = fixtures("c1");
    std::fs::write(dir.join("x\u{9b}31m.md"), "# hi\n").unwrap();
    let output = run_in(
        &dir,
        &[
            "--report",
            "json",
            "--batch",
            "--dry-run",
            "x\u{9b}31m.md",
            "a.md",
        ],
    );
    assert!(
        !output.stderr.windows(2).any(|pair| pair == [0xc2, 0x9b]),
        "a raw C1 control on stderr: {:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("\\u009b"), "{text}");
    let value = envelope(&output.stderr, false);
    let names: Vec<&str> = value["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["resource"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"x\u{9b}31m.md"), "{value}");
}

/// Every row of the exit-code table (docs/cli-contract.md).
#[cfg(unix)]
#[test]
fn every_row_of_the_exit_code_table() {
    use std::os::unix::fs::PermissionsExt;
    let dir = fixtures("exits");
    let script = dir.join("not-executable.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();
    let script = script.to_string_lossy().into_owned();
    let table: &[(&[&str], u8, &str)] = &[
        (&["-p", "hi"], 0, "success"),
        (&["--bogus"], 2, "usage"),
        (&["missing.md"], 3, "input"),
        (&["json", "bad.json"], 4, "data"),
        (
            &[
                "bench",
                "compare",
                "base.json",
                "new.json",
                "--threshold",
                "10",
            ],
            5,
            "gate",
        ),
        (&["spin", "--", "/nonexistent/program"], 127, "command"),
        (&["spin", "--", &script], 126, "command"),
        (&["spin", "--", "sh", "-c", "exit 7"], 7, "command"),
        // A child's 1 to 5 are its own, not the CLI's classes.
        (&["spin", "--", "sh", "-c", "exit 2"], 2, "command"),
        // A `--help` after the program is the program's: the run still
        // ends with rich's envelope.
        (&["spin", "sh", "-c", "exit 7", "--help"], 7, "command"),
        (&["capture", "--", "sh", "-c", "exit 7"], 7, "command"),
        (
            &["capture", "--", "sh", "-c", "kill -TERM $$"],
            143,
            "command",
        ),
    ];
    for (args, code, class) in table {
        let mut full = vec!["--report", "json"];
        full.extend_from_slice(args);
        let output = run_in(&dir, &full);
        assert_eq!(
            output.status.code(),
            Some(i32::from(*code)),
            "{args:?}: {output:?}"
        );
        let value = envelope(&output.stderr, false);
        assert_eq!(value["code"], *class, "{args:?}: {value}");
        assert_eq!(value["exit_code"], *code, "{args:?}: {value}");
    }
}

/// 130 for Ctrl+C, with its envelope; SIGTERM kills (the shell shows 143).
#[cfg(unix)]
#[test]
fn an_interrupt_exits_130_and_sigterm_kills() {
    use std::os::unix::process::ExitStatusExt;
    let dir = fixtures("signals");
    let start = || {
        let child = bin()
            .args(["--report", "json", "log", "-f", "e.jsonl"])
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Until it is following the file.
        std::thread::sleep(std::time::Duration::from_millis(800));
        child
    };
    let child = start();
    let kill = |signal: &str, pid: u32| {
        Command::new("kill")
            .args([signal, &pid.to_string()])
            .status()
            .unwrap();
    };
    kill("-INT", child.id());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    let value = envelope(&output.stderr, false);
    assert_eq!(value["code"], "interrupted");
    let child = start();
    kill("-TERM", child.id());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.signal(), Some(15), "{output:?}");
}

#[test]
fn the_contract_page_names_every_documented_variable() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join("docs/cli-contract.md")).unwrap();
    let output = bin().arg("--help").output().unwrap();
    let help = String::from_utf8(output.stdout).unwrap();
    let section = help
        .split("Environment:")
        .nth(1)
        .expect("an Environment section")
        .split("\n\n")
        .skip(1)
        .take_while(|block| !block.starts_with("With no RESOURCE"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut seen = 0;
    for line in section.lines() {
        let Some(names) = line.trim().strip_prefix("- ") else {
            continue;
        };
        let names = names.split(':').next().unwrap_or_default();
        for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            seen += 1;
            assert!(
                page.contains(&format!("`{name}`")),
                "{name} is not on the page"
            );
        }
    }
    assert!(seen > 20, "read {seen} names from:\n{section}");
}
