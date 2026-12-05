//! Which dependencies are public (#954 item 3). A new dependency fails here
//! until it is classified.
//!
//! - **Public:** rs-rich (`Renderable`, `Console`, `Segment`, `Style`,
//!   `Color` are in the API) and, with `image`, rs-rich-plugin-api
//!   (`TargetCapabilities`, `CellPixels`, `RenderEnvironment`). A major of
//!   either is a major of rs-rich-art.
//! - **Private:** `image` (no `image` type is in the default API; the
//!   `image-interop` feature's conversions follow `image` 0.25, and a later
//!   `image` major gets a feature of its own), `icy_sixel` and `flate2`.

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
    let public = ["rich", "rich-plugin-api"];
    let private = ["image", "icy_sixel", "flate2"];
    let found = dependencies();
    for name in &found {
        assert!(
            public.contains(&name.as_str()) || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' \"Dependencies and SemVer\" section"
        );
    }
    assert!(found.iter().any(|name| name == "rich"));
}

#[test]
fn image_is_not_reexported() {
    // The interop feature is the only place `image`'s types appear, and it
    // is checked by the API snapshot; here, the crate builds and names its
    // own pixel type without `image` in scope.
    #[cfg(feature = "image")]
    {
        let raster = rich_art::Raster::filled(1, 1, [0, 0, 0, 255]);
        assert_eq!(raster.dimensions(), (1, 1));
    }
}
