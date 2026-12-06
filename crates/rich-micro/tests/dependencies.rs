//! Which dependencies are public (#955 item 12). A new dependency fails here
//! until it is classified.
//!
//! - **Public:** rs-rich (`Text`, `Console`, `Segment`, `Style` are in the
//!   API), rs-rich-ext (`GraphicsEnvironment`, `capabilities::Environment`,
//!   `PlacementSource`, `cli_doc::Explanation`/`Precedence`),
//!   rs-rich-plugin-api (`Plugin`, `TextTransform`, `PluginError`) and
//!   rs-rich-art (`Raster`, `AnimationFrame`, `FrameBudget`, `CellPixels`,
//!   `DecodeLimits`, `ImageFit`, `ImageAnchor`, `ImageColorMode`, `Dither`,
//!   `ImageTransforms`). A major of any of them is a major of rs-rich-micro;
//!   a major of rs-rich-micro is a major of rs-rich-interact's and
//!   rs-rich-intuituive's `micro` features.
//! - **Private:** `image` (pixel work only), `serde_json` (reading
//!   manifests; `PackageSpec::manifest` gives bytes), `pulldown-cmark`,
//!   `zip`, `flate2`, `sha2` and, on Unix, `libc`.

/// The keys of every `[dependencies]` table (the plain one and the
/// per-target ones), in order.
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
    let public = ["rich", "rich-ext", "rich-plugin-api", "rich-art"];
    let private = [
        "image",
        "serde_json",
        "pulldown-cmark",
        "zip",
        "flate2",
        "sha2",
        "libc",
    ];
    let found = dependencies();
    for name in &found {
        assert!(
            public.contains(&name.as_str()) || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    for name in public {
        assert!(found.iter().any(|f| f == name), "{name} is gone");
    }
}

#[test]
fn the_manifest_is_bytes_not_a_json_value() {
    // `serde_json` is private: the manifest `create` writes is handed out
    // as the bytes it writes.
    let processed = rich_micro::pipeline::Pipeline::new(rich_micro::CellSize::default())
        .process_image(&rich_art::Raster::filled(4, 4, [0, 0, 0, 255]));
    let bytes: Vec<u8> =
        rich_micro::create::PackageSpec::new("ok", "a square").manifest(&processed);
    assert!(bytes.starts_with(b"{"));
}
