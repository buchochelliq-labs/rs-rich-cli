//! Which dependencies are public (#961 item 19). A new dependency fails
//! here until it is classified, here and in the crate docs' "Dependencies
//! and SemVer".
//!
//! - **Public:** rs-rich-intuituive (`app::app` returns its `App`). An
//!   intuiTUIve major is a major of Noctiluca.
//! - **A major with it:** rs-rich-embed, the browser underneath
//!   (`ChromeBackend`): what Chrome is started with and how its profile is
//!   kept follow it, so an embed major is a Noctiluca major too, though no
//!   embed type is named in the API.
//! - **Private:** rs-rich, rs-rich-interact, rs-rich-ext, rs-rich-art,
//!   serde_json, image, toml, toml_edit and libc. None of their types is in
//!   the API: `serde_json` left it with the sealed `Engine` (item 3).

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
    let public = ["rich-intuituive"];
    let major_with_it = ["rich-embed"];
    let private = [
        "rich",
        "rich-interact",
        "rich-ext",
        "rich-art",
        "serde_json",
        "image",
        "toml",
        "toml_edit",
        "libc",
    ];
    let found = dependencies();
    for (name, _) in &found {
        assert!(
            public.contains(&name.as_str())
                || major_with_it.contains(&name.as_str())
                || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    for name in public.iter().chain(&major_with_it) {
        assert!(found.iter().any(|(found, _)| found == name), "{name}");
    }
}

/// No exact pin: the stable crates of the workspace and third-party ones
/// take compatible releases.
#[test]
fn nothing_is_pinned_exactly() {
    for (name, rest) in dependencies() {
        assert!(!rest.contains("\"="), "{name} is pinned exactly: {rest}");
    }
}

/// The public chain: what `app::app` returns is intuiTUIve's `App`, and the
/// `Engine` it takes is `Send` (so a backend can move to its thread).
#[test]
fn the_app_is_intuituives() {
    fn takes(_: fn(Box<dyn noctiluca::Engine>, noctiluca::app::Options) -> rich_intuituive::App) {}
    takes(noctiluca::app::app);
}
