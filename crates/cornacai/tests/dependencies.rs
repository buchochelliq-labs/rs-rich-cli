//! Which dependencies are public (#962 item 27). A new dependency fails
//! here until it is classified, here and in the crate docs' "Dependencies
//! and SemVer".
//!
//! - **Public:** rs-rich-intuituive (`app` returns its `App`), rs-rich-acp
//!   (`Launch::replay` takes its `Transcript`) and rs-rich-embed
//!   (`Options::shell_pane` takes its `TerminalPane`). A major of any of
//!   them is a major of Cornacai.
//! - **Private:** rs-rich-ext, rs-rich-marketplace, serde_json, toml,
//!   toml_edit and pulldown-cmark. None of their types is in the API.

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
    let public = ["rich-intuituive", "rich-acp", "rich-embed"];
    let private = [
        "rich-ext",
        "rich-marketplace",
        "serde_json",
        "toml",
        "toml_edit",
        "pulldown-cmark",
    ];
    let found = dependencies();
    for (name, _) in &found {
        assert!(
            public.contains(&name.as_str()) || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    for name in public {
        assert!(found.iter().any(|(found, _)| found == name), "{name}");
    }
}

/// No exact pin: rs-rich-marketplace is taken with a caret requirement (the
/// workspace's exact pin is rs-rich-cli's, for its `__private` use).
#[test]
fn nothing_is_pinned_exactly() {
    for (name, rest) in dependencies() {
        assert!(!rest.contains("\"="), "{name} is pinned exactly: {rest}");
        if name == "rich-marketplace" {
            assert!(
                !rest.contains("workspace"),
                "{name} takes the workspace's pin: {rest}"
            );
        }
    }
}

/// The public chain: what `app` returns is intuiTUIve's `App`, a replay
/// takes rs-rich-acp's `Transcript`, and a shell pane is rs-rich-embed's
/// `TerminalPane`.
#[test]
fn the_api_names_these_crates_types() {
    fn app(_: fn(cornacai::Options) -> (rich_intuituive::App, cornacai::Handle)) {}
    app(cornacai::app);
    fn replay(
        _: fn(rich_acp::replay::Transcript, Option<std::time::Duration>) -> cornacai::Launch,
    ) {
    }
    replay(cornacai::Launch::replay);
    let _pane = |options: cornacai::Options| {
        options.shell_pane(|| rich_embed::terminal_with(rich_embed::ReplayHost::new()))
    };
}
