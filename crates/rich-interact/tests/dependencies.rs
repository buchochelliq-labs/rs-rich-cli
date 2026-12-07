//! Which dependencies are public (#957 item 1). A new dependency fails here
//! until it is classified, here and in the crate docs' "Dependencies and
//! SemVer".
//!
//! - **Public:** rs-rich (`Segment`, `Style`, `Text`, `Console` and
//!   `Renderable` throughout) and rs-rich-ext (its frame's
//!   `PlacementSource`, `data::{Path, Node}`, `log_stream::Record`,
//!   `ExtensionRegistry` and, through it, rs-rich-plugin-api's
//!   `PluginComponent` in `PluginView::new`). A major of any of these is a
//!   major of rs-rich-interact.
//! - **Public behind a feature:** rs-rich-micro (`micro`: `MicroAsset`,
//!   `MicroRegistry`) and crossterm (`crossterm`: the event converters,
//!   following crossterm 0.29).
//! - **Private:** fancy-regex (behind `edit::Search`), termion and termwiz
//!   (the backends), filedescriptor, signal-hook, libc and windows-sys.
//!
//! Downstream, rs-rich-intuituive re-exports a curated part of the crate
//! as `rich_intuituive::interact` (the event model, `Component`, the
//! session, `keymap`, `caret`, `edit`, `edit_keys`, `datetime`, `dates`,
//! `headless`), so a major of rs-rich-interact that changes those is a
//! major of rs-rich-intuituive, and through it of rs-rich-embed and
//! Noctiluca; the last test pins that re-export, so the chain is written
//! down again if it changes.

/// The keys of every dependency table (`[dependencies]` and the
/// target-specific ones), in order.
fn dependencies() -> Vec<String> {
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
            let (name, _) = line.split_once('=').unwrap();
            found.push(name.trim().trim_end_matches(".workspace").to_string());
        }
    }
    found
}

#[test]
fn every_dependency_is_classified() {
    let public = ["rich", "rich-ext"];
    let public_behind_a_feature = ["rich-micro", "crossterm"];
    let private = [
        "fancy-regex",
        "termion",
        "termwiz",
        "filedescriptor",
        "signal-hook",
        "libc",
        "windows-sys",
    ];
    let found = dependencies();
    for name in &found {
        assert!(
            public.contains(&name.as_str())
                || public_behind_a_feature.contains(&name.as_str())
                || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    for name in public {
        assert!(found.iter().any(|found| found == name), "{name}");
    }
}

/// The default build names no backend library's type: crossterm's events
/// are public only behind the opt-in `crossterm` feature.
#[test]
fn the_crossterm_feature_is_opt_in() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read manifest");
    let default = manifest
        .lines()
        .find(|line| line.starts_with("default = "))
        .expect("a default feature list");
    assert!(!default.contains("crossterm"), "{default}");
    assert!(manifest.lines().any(|line| line == "crossterm = []"));
}

/// rs-rich-intuituive re-exports a curated part of this crate: an
/// rs-rich-interact major that changes it is an intuiTUIve major (and so
/// rs-rich-embed's and Noctiluca's); one that changes only the built-in
/// components is not.
#[test]
fn intuituive_re_exports_a_curated_part_of_this_crate() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../rich-intuituive/src/lib.rs");
    let Ok(lib) = std::fs::read_to_string(path) else {
        // Outside the workspace (a packaged crate): nothing to check.
        return;
    };
    assert!(
        lib.contains("pub mod interact {") && !lib.contains("pub use rich_interact as interact"),
        "intuiTUIve's re-export of rs-rich-interact changed: update the chain in the crate docs \
         and this test"
    );
}
