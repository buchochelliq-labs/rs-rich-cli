//! The `--report json` envelope, schema version 1, and the notices that go
//! in it (#964 items 7, 15 and 16; [`docs/cli-contract.md`](https://buchochelliq-labs.github.io/rs-rich-cli/cli-contract/)).
//!
//! A run with `--report json` writes **exactly one** envelope to standard
//! error, whatever way it ends: [`begin`] starts the run, the commands
//! [`record`] the envelope they have (their result, or their failure), and
//! [`end`] writes it, or one made from the exit status when a command
//! recorded none (a cancelled prompt, an interrupt, a child's status, a
//! command that only reports failures). The first envelope recorded wins.
//!
//! Warnings and notes go through [`notice`]: on standard error as a `rich:
//! warning: …` line, or with `--report json` into the envelope's `notices`,
//! so standard error stays one JSON document.
//!
//! The envelope and the JSON documents commands write to standard output
//! go through [`to_json`]/[`to_json_pretty`], which escape DEL, the C1
//! controls and the bidirectional and invisible format characters as
//! `\uXXXX`: the JSON value is the same, and no terminal acts on them.

use std::process::ExitCode;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

/// The envelope's `schema_version`. Adding a field, or a `code` or `kind`
/// value, keeps it; removing or retyping a field needs version 2 and a CLI
/// major.
pub(crate) const SCHEMA_VERSION: u64 = 1;

/// How loud a notice is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    /// Information: `rich: note: …`.
    Note,
    /// Something the user should know went wrong or was skipped: `rich:
    /// warning: …`.
    Warning,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Note => "note",
            Level::Warning => "warning",
        }
    }
}

/// What a command reports: the parts of the envelope it decides.
#[derive(Debug, Clone)]
pub(crate) struct Envelope {
    ok: bool,
    code: &'static str,
    exit_code: u8,
    message: Option<String>,
    kind: Option<&'static str>,
    result: Value,
}

impl Envelope {
    /// A success with `result`.
    pub(crate) fn success(result: Value) -> Self {
        Envelope {
            ok: true,
            code: "success",
            exit_code: 0,
            message: None,
            kind: None,
            result,
        }
    }

    /// A failure of class `code` (its name) exiting `exit_code`, saying
    /// `message`.
    pub(crate) fn failure(code: &'static str, exit_code: u8, message: impl Into<String>) -> Self {
        Envelope {
            ok: false,
            code,
            exit_code,
            message: Some(message.into()),
            kind: None,
            result: Value::Object(Map::new()),
        }
    }

    /// Set `result`: the command's own data, `{}` when it has none.
    pub(crate) fn result(mut self, result: Value) -> Self {
        self.result = result;
        self
    }

    /// Set `error.kind`: why a failure happened, within its class
    /// (`verification`, `rollback`, `mismatch`, …; the contract page lists
    /// them, and the list only grows).
    pub(crate) fn kind(mut self, kind: Option<&'static str>) -> Self {
        self.kind = kind;
        self
    }

    /// The envelope for an exit status no command reported, as its class
    /// says: 0 success, 1 cancelled, 2 usage, 3 input, 4 data, 5 gate, 130
    /// interrupted; `spin`'s and `capture`'s other statuses (the child's,
    /// 1 to 5 included, and 126, 127) are `command`, and any other status
    /// above 128 a signal.
    pub(crate) fn from_status(status: u8, command: &str) -> Self {
        if status == 0 {
            return Envelope::success(Value::Object(Map::new()));
        }
        // `spin` and `capture` record their own failures, so a status they
        // leave unreported is the child's, even 1 to 5.
        let (code, message) = match (status, command) {
            (130, _) => ("interrupted", "interrupted".to_string()),
            (_, "spin" | "capture") => ("command", format!("the command exited {status}")),
            (1, _) => ("cancelled", "cancelled".to_string()),
            (2, _) => ("usage", "usage error".to_string()),
            (3, _) => ("input", "input error".to_string()),
            (4, _) => ("data", "data error".to_string()),
            (5, _) => ("gate", "a check failed".to_string()),
            (129.., _) => ("interrupted", format!("stopped by signal {}", status - 128)),
            _ => ("command", format!("exited {status}")),
        };
        Envelope::failure(code, status, message)
    }
}

/// This run's report state.
struct Run {
    json: bool,
    informational: bool,
    command: String,
    experimental: bool,
    notices: Vec<(Level, String)>,
    envelope: Option<Envelope>,
}

static RUN: Mutex<Run> = Mutex::new(Run {
    json: false,
    informational: false,
    command: String::new(),
    experimental: false,
    notices: Vec::new(),
    envelope: None,
});

fn run() -> std::sync::MutexGuard<'static, Run> {
    RUN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start a run of `args` (already through the shared tokenizer): whether
/// it asked for `--report json`, which command it is, and whether that is
/// experimental.
pub(crate) fn begin(args: &[String]) {
    let command = crate::cli_args::command_path(args);
    let experimental = crate::cli_args::experimental(args, &command);
    let informational = crate::cli_args::informational(args, &command);
    let mut run = run();
    run.json = crate::wants_json_report(args);
    run.informational = informational;
    run.command = command;
    run.experimental = experimental;
    run.notices.clear();
    run.envelope = None;
}

/// Whether this run writes a JSON envelope.
pub(crate) fn json() -> bool {
    run().json
}

/// A command found its `--report json` only after parsing (a config
/// profile's `report = "json"`, or a parser that read it itself).
pub(crate) fn set_json(json: bool) {
    if json {
        run().json = true;
    }
}

/// `--help` or `--version` was printed: no envelope (#964 item 7c).
pub(crate) fn informational() {
    run().informational = true;
}

/// The run turned out to use an experimental part: an `.mmd` or `.dot`
/// file detected by extension, an Arrow schema.
pub(crate) fn mark_experimental() {
    run().experimental = true;
}

/// A notice: with `--report json`, into `notices`; else on standard error
/// as `rich: LEVEL: MESSAGE`.
pub(crate) fn notice(level: Level, message: impl Into<String>) {
    let message = message.into();
    let mut run = run();
    if run.json {
        run.notices.push((level, message));
    } else {
        drop(run);
        eprintln!("rich: {}: {message}", level.name());
    }
}

/// A warning ([`notice`] at [`Level::Warning`]).
pub(crate) fn warn(message: impl Into<String>) {
    notice(Level::Warning, message);
}

/// A line a command writes to standard error as it is (a progress line,
/// a per-file status), or with `--report json` a notice at `level`
/// holding `message` (the line without its `rich: …:` prefix).
pub(crate) fn line(level: Level, human: impl std::fmt::Display, message: impl Into<String>) {
    let mut run = run();
    if run.json {
        run.notices.push((level, message.into()));
    } else {
        drop(run);
        eprintln!("{human}");
    }
}

/// Record this run's envelope. The first one recorded is the one written.
pub(crate) fn record(envelope: Envelope) {
    let mut run = run();
    if run.envelope.is_none() {
        run.envelope = Some(envelope);
    }
}

/// End the run that exits `code`: with `--report json`, write its one
/// envelope (the recorded one, or one made from `code`) to standard error.
pub(crate) fn end(code: ExitCode) -> ExitCode {
    let mut run = run();
    // `--help` and `--version` print their text and no envelope; a
    // command that recorded one (`config show` returns as help does) has
    // one.
    if !run.json || (run.informational && run.envelope.is_none()) {
        run.notices.clear();
        run.envelope = None;
        return code;
    }
    let status = status_of(code);
    let envelope = run
        .envelope
        .take()
        .unwrap_or_else(|| Envelope::from_status(status, &run.command));
    let notices = std::mem::take(&mut run.notices);
    let value = document(&envelope, &run.command, run.experimental, &notices);
    drop(run);
    use std::io::Write;
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{}", to_json(&value));
    let _ = stderr.flush();
    code
}

/// The number an [`ExitCode`] exits with (it has no accessor).
pub(crate) fn status_of(code: ExitCode) -> u8 {
    (0..=u8::MAX)
        .find(|n| ExitCode::from(*n) == code)
        .unwrap_or(1)
}

/// The envelope as JSON, its fields in the documented order.
fn document(
    envelope: &Envelope,
    command: &str,
    experimental: bool,
    notices: &[(Level, String)],
) -> Value {
    let mut out = Map::new();
    out.insert("schema_version".into(), json!(SCHEMA_VERSION));
    out.insert("ok".into(), json!(envelope.ok));
    out.insert("code".into(), json!(envelope.code));
    out.insert("exit_code".into(), json!(envelope.exit_code));
    out.insert("command".into(), json!(command));
    if let Some(message) = &envelope.message {
        // Messages quote paths and other input: shown, never executed.
        let message = crate::controls::shown(message);
        out.insert("message".into(), json!(message));
        let mut error = Map::new();
        error.insert("message".into(), json!(message));
        if let Some(kind) = envelope.kind {
            error.insert("kind".into(), json!(kind));
        }
        out.insert("error".into(), Value::Object(error));
    }
    out.insert("result".into(), envelope.result.clone());
    if !notices.is_empty() {
        out.insert(
            "notices".into(),
            notices
                .iter()
                .map(|(level, message)| {
                    json!({"level": level.name(), "message": crate::controls::shown(message)})
                })
                .collect(),
        );
    }
    if experimental {
        out.insert("experimental".into(), json!(true));
    }
    Value::Object(out)
}

/// Whether the JSON writer escapes `c` as `\uXXXX`: DEL, the C1 controls,
/// and the bidirectional and invisible format characters (serde_json
/// already escapes C0).
fn escaped(c: char) -> bool {
    c == '\u{7f}'
        || ('\u{80}'..='\u{9f}').contains(&c)
        || rich_ext::sanitize::is_bidi_control(c)
        || crate::controls::hidden_format(c)
}

/// `text` (JSON) with every [`escaped`] character as `\uXXXX`. Those
/// characters only occur inside JSON strings, where the escape means the
/// same character.
fn escape(text: String) -> String {
    if !text.chars().any(escaped) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if escaped(c) {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `value` as one line of JSON, terminal-safe.
pub(crate) fn to_json(value: &Value) -> String {
    escape(serde_json::to_string(value).unwrap_or_else(|_| "null".into()))
}

/// `value` as indented JSON, terminal-safe.
pub(crate) fn to_json_pretty(value: &Value) -> String {
    escape(serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_and_format_characters_are_escaped_losslessly() {
        let text = "a\u{7f}b\u{9b}c\u{85}d\u{202e}e\u{200b}f\u{feff}g\u{200d}h";
        let written = to_json(&json!({ "name": text }));
        for raw in [
            '\u{7f}', '\u{9b}', '\u{85}', '\u{202e}', '\u{200b}', '\u{feff}',
        ] {
            assert!(!written.contains(raw), "{raw:?} in {written}");
        }
        assert!(written.contains("\\u009b"), "{written}");
        // The zero-width joiner stays: emoji sequences need it.
        assert!(written.contains('\u{200d}'));
        let back: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(back["name"], text);
    }

    #[test]
    fn statuses_map_to_their_classes() {
        let class = |status, command| Envelope::from_status(status, command).code;
        assert_eq!(class(0, ""), "success");
        assert_eq!(class(1, "choose"), "cancelled");
        assert_eq!(class(2, ""), "usage");
        assert_eq!(class(3, ""), "input");
        assert_eq!(class(4, ""), "data");
        assert_eq!(class(5, "record"), "gate");
        assert_eq!(class(130, "log"), "interrupted");
        assert_eq!(class(127, "spin"), "command");
        assert_eq!(class(7, "capture"), "command");
        assert_eq!(class(2, "spin"), "command");
        assert_eq!(class(1, "capture"), "command");
        assert_eq!(class(130, "spin"), "interrupted");
        assert_eq!(class(143, "serve"), "interrupted");
        assert!(Envelope::from_status(4, "").message.is_some());
    }

    #[test]
    fn exit_codes_read_back() {
        for n in [0u8, 1, 5, 130, 255] {
            assert_eq!(status_of(ExitCode::from(n)), n);
        }
    }

    #[test]
    fn the_document_has_every_required_field_in_order() {
        let value = document(
            &Envelope::failure("data", 4, "bad\u{1b}[31m").kind(Some("verification")),
            "plugin install",
            true,
            &[(Level::Warning, "w".into())],
        );
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "schema_version",
                "ok",
                "code",
                "exit_code",
                "command",
                "message",
                "error",
                "result",
                "notices",
                "experimental"
            ]
        );
        assert_eq!(value["error"]["kind"], "verification");
        assert!(!value["message"].as_str().unwrap().contains('\u{1b}'));
        assert_eq!(
            value["notices"][0],
            json!({"level": "warning", "message": "w"})
        );
    }
}
