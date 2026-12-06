//! Which dependencies are public (#960 item 11). A new dependency fails here
//! until it is classified.
//!
//! - **Public:** serde (`Serialize`/`Deserialize` on every message, the
//!   bounds of `Connection::request` and `Pending`) and serde_json
//!   (`Value` in free-form fields, extensions and transcripts,
//!   `serde_json::Error` in `Error::Json`). Both are the protocol: a major
//!   of either is a major of rs-rich-acp.
//! - **Private:** none.

/// The `[dependencies]` table's lines, by name.
fn dependencies() -> Vec<(String, String)> {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read manifest");
    let mut in_dependencies = false;
    let mut found = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_dependencies = line == "[dependencies]";
            continue;
        }
        if in_dependencies && !line.is_empty() && !line.starts_with('#') {
            let (name, _) = line.split_once('=').unwrap();
            let name = name.trim().trim_end_matches(".workspace").to_string();
            found.push((name, line.to_string()));
        }
    }
    found
}

#[test]
fn every_dependency_is_classified() {
    let public = ["serde", "serde_json"];
    let found = dependencies();
    for (name, _) in &found {
        assert!(
            public.contains(&name.as_str()),
            "{name} is not classified: add it here and in the crate docs' \"Stability\" section"
        );
    }
    assert_eq!(found.len(), public.len());
}

/// serde_json without `preserve_order`: a dependent's `Map` keeps the order
/// it chose.
#[test]
fn serde_json_does_not_turn_on_preserve_order() {
    let (_, line) = dependencies()
        .into_iter()
        .find(|(name, _)| name == "serde_json")
        .unwrap();
    assert!(!line.contains("preserve_order"), "{line}");
    assert!(!line.contains("workspace"), "{line}");
}
