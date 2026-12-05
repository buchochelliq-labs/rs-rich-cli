//! Which dependencies are public, and at which major (#953 items 11 and
//! 12). A new dependency fails here until it is classified.
//!
//! - **Public:** `semver`, re-exported whole, whose `Version` and
//!   `VersionReq` appear in the API. It follows semver 1.x: an incompatible
//!   `semver` major is a major of this crate.
//! - **Private:** everything else. No type of rs-rich, `minisign-verify`,
//!   `sha2`, `zip`, `flate2`, `serde` or `serde_json` is in the API, and
//!   `ureq`'s only appear under the hidden `__private` module, outside
//!   SemVer. rs-rich-plugin-api is not a dependency at all: the host passes
//!   its versions in (`Host::new`).

/// `name`: the `[dependencies]` table's keys, in order.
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
    let public = ["semver"];
    let private = [
        "rich",
        "minisign-verify",
        "serde_json",
        "serde",
        "sha2",
        "zip",
        "flate2",
        "ureq",
    ];
    for (name, _) in dependencies() {
        assert!(
            public.contains(&name.as_str()) || private.contains(&name.as_str()),
            "{name} is neither a public nor a private dependency: classify it here and in the \
             crate docs' Stability section"
        );
        assert_ne!(name, "rich-plugin-api", "the host passes its versions in");
    }
}

#[test]
fn the_public_dependency_is_semver_1() {
    let (_, requirement) = dependencies()
        .into_iter()
        .find(|(name, _)| name == "semver")
        .expect("semver is a dependency");
    assert_eq!(requirement, "\"1\"");
    // The re-export is the crate itself, at 1.x.
    let version = rich_marketplace::semver::Version::parse("1.0.0").unwrap();
    assert_eq!(version.major, 1);
}
