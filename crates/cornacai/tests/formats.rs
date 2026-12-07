//! The formats Cornacai promises for 1.x (`docs/formats/cornacai-*.md`):
//! `config.toml` and `sessions.jsonl` as 0.1 writes them read in every 1.x.
//! A key may be added in a minor; none is removed: update the documents
//! and these files together.

use std::path::Path;

use cornacai::__private::testing::{parse_config, session_line};

fn formats() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/formats")
}

#[test]
fn a_config_of_0_1_reads_with_no_warning() {
    let text = std::fs::read_to_string(formats().join("config-1.toml")).unwrap();
    assert_eq!(parse_config(&text), Ok(Vec::new()));
    let listed = parse_config("agent = { listing = \"echo-agent\" }\n");
    assert_eq!(listed, Ok(Vec::new()));
    // The example in the format document reads too.
    let doc = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/formats/cornacai-config.md"),
    )
    .unwrap();
    let example = doc
        .split("```toml\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    assert_eq!(parse_config(example), Ok(Vec::new()));
}

#[test]
fn sessions_of_0_1_read_and_write_back_the_same() {
    let text = std::fs::read_to_string(formats().join("sessions-1.jsonl")).unwrap();
    for line in text.lines() {
        assert_eq!(session_line(line).as_deref(), Some(line));
    }
    // A line with no schema (Cornacai 0.0.x) reads as schema 1.
    let old = r#"{"id":"s","agent":"a","cwd":"/w","title":"t","lastUsed":1}"#;
    let read = session_line(old).unwrap();
    let value: serde_json::Value = serde_json::from_str(&read).unwrap();
    assert_eq!(value["schema"], 1);
    // The keys the document lists, and no more.
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["agent", "cwd", "id", "lastUsed", "schema", "title"]);
}
