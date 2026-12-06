//! Which dependencies are public (#959 item 6). A new dependency fails here
//! until it is classified, here and in the crate docs' "Dependencies and
//! SemVer".
//!
//! - **Public:** rs-rich (`Segment`) and rs-rich-intuituive (`Node`,
//!   `Ctx`, `Signal`, and through its `interact` re-export
//!   rs-rich-interact's `Key` and `Mouse`). A major of either is a major
//!   of rs-rich-embed.
//! - **Public behind a feature:** serde_json (`chrome`: `DevTools::call`,
//!   `DevToolsEvent::params`, `ChromeEngine::key_events`), following
//!   serde_json 1.x.
//! - **Private:** rs-rich-record (the emulator), portable-pty, tungstenite,
//!   image, command-fds, libc and win32job.
//!
//! Downstream, Noctiluca and Cornacai name rs-rich-embed's types in their
//! own APIs, so a major here is a major of each.

/// The dependency tables' entries (`[dependencies]` and the target-specific
/// ones), as (name, rest of the line).
fn dependencies() -> Vec<(String, String)> {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read manifest");
    let mut in_dependencies = false;
    let mut found = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_dependencies = line == "[dependencies]"
                || (line.starts_with("[target.") && line.ends_with(".dependencies]"));
            continue;
        }
        if in_dependencies && !line.is_empty() && !line.starts_with('#') {
            let (name, rest) = line.split_once('=').unwrap();
            let name = name.trim().trim_end_matches(".workspace").to_string();
            found.push((name, rest.trim().to_string()));
        }
    }
    found
}

#[test]
fn every_dependency_is_classified() {
    let public = ["rich", "rich-intuituive"];
    let public_behind_a_feature = ["serde_json"];
    let private = [
        "rich-record",
        "portable-pty",
        "tungstenite",
        "image",
        "command-fds",
        "libc",
        "win32job",
    ];
    let found = dependencies();
    for (name, _) in &found {
        assert!(
            public.contains(&name.as_str())
                || public_behind_a_feature.contains(&name.as_str())
                || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    for name in public {
        assert!(found.iter().any(|(found, _)| found == name), "{name}");
    }
}

/// The rest of the line declaring `name`.
fn declared(name: &str) -> String {
    dependencies()
        .into_iter()
        .find(|(found, _)| found == name)
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("{name} is not a dependency"))
}

/// No exact pin on a third-party crate: `command-fds`, whose code runs in
/// the child between fork and exec, takes patch releases only (`~`), and
/// the version the lockfile resolves is the one that was read. A new patch
/// release fails here until someone reads it and moves `REVIEWED` on.
#[test]
fn command_fds_takes_reviewed_patch_releases_only() {
    const REVIEWED: &str = "0.3.3";
    let line = declared("command-fds");
    assert!(line.contains("\"~0.3.3\""), "{line}");
    assert!(!line.contains("\"="), "an exact pin: {line}");
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("the workspace's lockfile");
    let locked: Vec<&str> = lock
        .split("[[package]]")
        .filter(|package| package.contains("name = \"command-fds\""))
        .filter_map(|package| {
            package
                .lines()
                .find_map(|line| line.strip_prefix("version = "))
                .map(|version| version.trim_matches('"'))
        })
        .collect();
    assert_eq!(
        locked,
        [REVIEWED],
        "command-fds changed in the lockfile: read the new release's fork-to-exec code, then \
         move REVIEWED on"
    );
}

/// serde_json is declared plainly, without the workspace's
/// `preserve_order` and `float_roundtrip`, and only with `chrome`.
#[test]
fn serde_json_is_plain_and_optional() {
    let line = declared("serde_json");
    assert!(line.contains("version = \"1\""), "{line}");
    assert!(line.contains("optional = true"), "{line}");
    assert!(!line.contains("workspace"), "{line}");
}

/// The emulator without the recorder, and intuiTUIve without its default
/// features: the workspace declares rs-rich-record so, and this crate
/// asks intuiTUIve for none.
#[test]
fn only_the_parts_used_are_built() {
    assert!(declared("rich-intuituive").contains("default-features = false"));
    let workspace =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .expect("the workspace's manifest");
    let record = workspace
        .lines()
        .find(|line| line.starts_with("rich-record ="))
        .expect("rich-record in the workspace");
    assert!(record.contains("default-features = false"), "{record}");
    let embed = declared("rich-record");
    assert!(!embed.contains("features = ["), "{embed}");
}

/// The public dependency chain: intuiTUIve re-exports rs-rich-interact, so
/// its key and mouse types reach this crate's API (`WebInput`); a change
/// of that re-export is a change of this crate's dependencies.
#[test]
fn interacts_types_come_through_intuituive() {
    let key = rich_intuituive::interact::Key::parse("ctrl+c").unwrap();
    let input = rich_embed::WebInput::Key(key);
    assert!(matches!(input, rich_embed::WebInput::Key(_)));
}
