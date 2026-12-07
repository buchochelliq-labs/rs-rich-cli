//! Which dependencies are public (#958 items 2 and 3). A new dependency
//! fails here until it is classified, here and in the crate docs'
//! "Dependencies and SemVer".
//!
//! - **Public:** rs-rich (re-exported whole as `rich`), rs-rich-ext (the
//!   screen, the painter, the charts; rs-rich-plugin-api's `CellPixels`
//!   through it) and rs-rich-interact, through the curated `interact`
//!   module only.
//! - **Public behind a feature:** rs-rich-art (`art`) and rs-rich-micro
//!   (`micro`).
//! - **Private:** cpal, alsa-sys, hound, notify, kasuari, chrono, libc,
//!   rustix, windows-sys, zip, flate2, tracing and tracing-subscriber. None
//!   of their types is in the API: the last test reads the API snapshot.
//!
//! Downstream, rs-rich-embed, rs-rich-web, Noctiluca and Cornacai name this
//! crate's types, so a major here is a major of each.

const PUBLIC: [&str; 3] = ["rich", "rich-ext", "rich-interact"];
const PUBLIC_BEHIND_A_FEATURE: [&str; 2] = ["rich-art", "rich-micro"];
const PRIVATE: [&str; 13] = [
    "cpal",
    "alsa-sys",
    "hound",
    "notify",
    "kasuari",
    "chrono",
    "libc",
    "rustix",
    "windows-sys",
    "zip",
    "flate2",
    "tracing",
    "tracing-subscriber",
];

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
    let found = dependencies();
    for name in &found {
        assert!(
            PUBLIC.contains(&name.as_str())
                || PUBLIC_BEHIND_A_FEATURE.contains(&name.as_str())
                || PRIVATE.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    for name in PUBLIC.iter().chain(&PUBLIC_BEHIND_A_FEATURE) {
        assert!(found.iter().any(|found| found == name), "{name}");
    }
}

/// The API snapshot (every feature) names no private dependency's type.
#[test]
fn the_api_names_no_private_dependency() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../api/rs-rich-intuituive.txt"
    );
    let Ok(snapshot) = std::fs::read_to_string(path) else {
        // Outside the workspace (a packaged crate): nothing to check.
        return;
    };
    for name in PRIVATE {
        let path = format!("{}::", name.replace('-', "_"));
        for line in snapshot.lines() {
            let named = line.match_indices(&path).any(|(at, _)| {
                // A path that starts with the crate's name: not the end of
                // a longer name, nor a module of another crate
                // (`rich_ext::adapters::tracing::EventLayer`).
                line[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == ':'))
            });
            assert!(!named, "the API names {name}: {line}");
        }
    }
    // tracing's install error is wrapped in intuiTUIve's own.
    assert!(!snapshot.contains("tracing_core::"));
}

/// The chain the crate docs write down: rs-rich whole, rs-rich-interact
/// through a curated module. Changing either changes this crate's
/// dependencies' SemVer weight.
#[test]
fn rich_is_re_exported_whole_and_interact_curated() {
    let style: intuituive::rich::Style = intuituive::rich::Style::parse("bold").unwrap();
    assert!(style.bold().unwrap_or(false));
    let key = intuituive::interact::Key::parse("ctrl+c").unwrap();
    assert_eq!(key, rich_interact::Key::parse("ctrl+c").unwrap());
    let lib = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"))
        .expect("read lib.rs");
    assert!(lib.contains("pub use rich;"));
    assert!(lib.contains("pub mod interact {"));
    assert!(
        !lib.contains("pub use rich_interact as interact"),
        "rs-rich-interact is re-exported whole again: every interact major would be an \
         intuiTUIve major"
    );
}
