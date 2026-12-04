//! rs-rich-macros's dependency list is part of what its users build, so it is
//! pinned here (#951 item 15): none is public, and `syn` is the 2.x line most
//! of the ecosystem shares, so a user compiles one `syn`. This fails if a
//! dependency is added, removed, or moves to another major.

/// `(name, requirement)` for each `[dependencies]` line of the manifest; a
/// workspace dependency's requirement reads `workspace`.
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
        if !in_dependencies || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').expect("a `name = …` line");
        let key = key.trim();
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
                .expect("a version in the table"),
            None => value.trim_matches('"').to_string(),
        };
        found.push((key.to_string(), requirement));
    }
    found
}

#[test]
fn the_dependency_list_is_pinned() {
    let found = dependencies();
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|(name, requirement)| (name.as_str(), requirement.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("rich", "workspace"),
            ("proc-macro2", "1"),
            ("proc-macro-crate", "3"),
            ("quote", "1"),
            ("syn", "2"),
        ],
        "rs-rich-macros's dependencies changed: update this test only with the change on record"
    );
}
