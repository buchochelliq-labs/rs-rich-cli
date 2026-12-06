//! Which dependencies are public (#956 item 17). A new dependency fails here
//! until it is classified.
//!
//! - **Public:** rs-rich (`Segment` in `render::segments_png`,
//!   `TerminalTheme` in `Theme`'s conversions) and rs-rich-ext (its frame in
//!   `render::frame_png` and `Snapshot::{to_frame, from_frame,
//!   export_frame}`). A major of either is a major of rs-rich-record, and a
//!   major of rs-rich-record is one of rs-rich-embed.
//! - **Private:** vt100 (behind `terminal::Screen`), fancy-regex (behind
//!   `tape::Pattern` and `tape::Mask`), portable-pty, png, gif, flate2,
//!   fontdue, ttf-parser, color_quant, serde_json and unicode-width: none of
//!   their types is in the API, so a release of any changes no signature
//!   here.

/// The `[dependencies]` table's keys, in order.
fn dependencies() -> Vec<String> {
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
            found.push(name.trim().trim_end_matches(".workspace").to_string());
        }
    }
    found
}

#[test]
fn every_dependency_is_classified() {
    let public = ["rich", "rich-ext"];
    let private = [
        "vt100",
        "unicode-width",
        "png",
        "gif",
        "flate2",
        "portable-pty",
        "fancy-regex",
        "serde_json",
        "color_quant",
        "fontdue",
        "ttf-parser",
    ];
    let found = dependencies();
    for name in &found {
        assert!(
            public.contains(&name.as_str()) || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    assert!(found.iter().any(|name| name == "rich"));
    assert!(found.iter().any(|name| name == "rich-ext"));
}

/// Without features the crate is the emulator: every dependency of the
/// recorder's and the renderer's is optional.
#[test]
fn the_recorder_and_renderer_are_optional() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read manifest");
    for name in [
        "portable-pty",
        "fancy-regex",
        "serde_json",
        "color_quant",
        "fontdue",
        "ttf-parser",
    ] {
        let line = manifest
            .lines()
            .find(|line| {
                line.starts_with(&format!("{name} ")) || line.starts_with(&format!("{name}."))
            })
            .unwrap_or_else(|| panic!("{name} is not a dependency"));
        assert!(
            line.contains("optional = true"),
            "{name} is not optional: {line}"
        );
    }
}
