//! rs-rich-ext's public dependencies are part of its API: their types appear
//! in it, so an incompatible major of one is an rs-rich-ext major (#952 item
//! 15, the crate docs' "Third-party types in the API"). This pins which
//! dependencies are public and at which major, and that every other
//! dependency is private. It fails if a dependency is added, removed, or
//! moves to another major: update it only with the change on record.

/// `(name, requirement)` for each dependency line of the manifest's
/// `[dependencies]` and `[target.*.dependencies]` tables; a workspace
/// dependency's requirement reads `workspace`.
fn dependencies(manifest: &str) -> Vec<(String, String)> {
    let mut in_dependencies = false;
    let mut found = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_dependencies = line == "[dependencies]"
                || (line.starts_with("[target.") && line.ends_with(".dependencies]"));
            continue;
        }
        if !in_dependencies || line.is_empty() || line.starts_with('#') || line.starts_with(']') {
            continue;
        }
        // The continuation of a multi-line table (`windows-sys`'s features).
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.starts_with('"') {
            continue;
        }
        if let Some(name) = key.strip_suffix(".workspace") {
            found.push((name.to_string(), "workspace".to_string()));
            continue;
        }
        let value = value.trim();
        let requirement = match value.strip_prefix('{') {
            Some(table) => table
                .split(',')
                .find_map(|part| {
                    let (k, v) = part.split_once('=')?;
                    (k.trim() == "version").then(|| v.trim().trim_matches('"').to_string())
                })
                .unwrap_or_else(|| "workspace".to_string()),
            None => value.trim_matches('"').to_string(),
        };
        found.push((key.to_string(), requirement));
    }
    found
}

/// The dependencies whose types are in rs-rich-ext's API, with the major
/// each requirement must stay on. The three crates of this repository are
/// covered by the crate docs' "The crates whose majors are this crate's".
const PUBLIC: &[(&str, &str)] = &[
    ("rich", "workspace"),
    ("rich-plugin-api", "workspace"),
    ("rich-macros", "workspace"),
    ("serde", "1"),
    ("serde_json", "workspace"),
    ("toml", "1"),
    ("anyhow", "1"),
    ("log", "0.4"),
    ("tracing", "0.1"),
    ("tracing-subscriber", "0.3"),
    ("clap", "4"),
];

/// The dependencies no public item names.
const PRIVATE: &[&str] = &[
    "fancy-regex",
    "syntect",
    "unicode-width",
    "saphyr-parser",
    "quick-xml",
    "libloading",
    "wasmi",
    "wasmparser",
    "qrcodegen",
    "rustix",
    "libc",
    "windows-sys",
];

/// Whether `requirement` stays on `major` (`"1.1"` is on `"1"`, `"0.4"` on
/// `"0.4"`).
fn on_major(requirement: &str, major: &str) -> bool {
    requirement == major || requirement.starts_with(&format!("{major}."))
}

#[test]
fn the_public_dependencies_are_pinned() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read manifest");
    let found = dependencies(&manifest);
    for (name, requirement) in &found {
        match PUBLIC.iter().find(|(public, _)| public == name) {
            Some((_, major)) => assert!(
                on_major(requirement, major),
                "{name} moved from {major} to {requirement}: a public dependency's major is an rs-rich-ext major"
            ),
            None => assert!(
                PRIVATE.contains(&name.as_str()),
                "{name} is a new dependency: add it to PUBLIC or PRIVATE, with the change on record"
            ),
        }
    }
    for (name, _) in PUBLIC {
        assert!(
            found.iter().any(|(found, _)| found == name),
            "{name} is no longer a dependency"
        );
    }
    for name in PRIVATE {
        assert!(
            found.iter().any(|(found, _)| found == name),
            "{name} is no longer a dependency"
        );
    }
}

#[test]
fn the_workspace_serde_json_is_1() {
    let manifest =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .expect("read the workspace manifest");
    let line = manifest
        .lines()
        .find(|line| line.starts_with("serde_json = "))
        .expect("the workspace's serde_json");
    assert!(line.contains("version = \"1\""), "{line}");
}
