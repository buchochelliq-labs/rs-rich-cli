//! Package and pack conformance (#580, #586): valid fixtures, malformed
//! manifests and hostile archives.

mod common;

use common::*;
use rich_micro::package::{Loaded, load, load_pack, load_package};
use rich_micro::{AssetKind, ImageFormat, Layer, MicroError, PackageLimits, PackageLocation};
use serde_json::json;

fn limits() -> PackageLimits {
    PackageLimits::default()
}

#[test]
fn fixtures_load() {
    let root = fixtures().join("builtin");
    let check = load_package(&root.join("check.richmicro"), Layer::BuiltIn, &limits()).unwrap();
    assert_eq!(check.name(), "status/check");
    assert_eq!(check.kind(), AssetKind::Static);
    assert_eq!(check.size().to_string(), "2x1");
    assert_eq!(check.alt(), "green check mark");
    assert_eq!(check.fallback().emoji.as_deref(), Some("✅"));
    assert_eq!(check.aliases(), ["check"]);
    assert_eq!(check.license(), Some("CC0-1.0"));
    assert_eq!(check.origin().layer, Layer::BuiltIn);
    let image = check.variants().static_image.as_ref().unwrap();
    assert_eq!((image.info.width, image.info.height), (16, 16));
    // Read on demand, not kept.
    let bytes = check.read_variant(image, &limits()).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"));

    let spark = load_package(&root.join("spark.richmicro"), Layer::BuiltIn, &limits()).unwrap();
    assert_eq!(spark.kind(), AssetKind::Animated);
    let animation = spark.variants().animation.as_ref().unwrap();
    assert_eq!(
        (animation.info.format, animation.info.frames),
        (ImageFormat::Gif, 3)
    );

    let dot = load_package(&root.join("dot.richmicro"), Layer::BuiltIn, &limits()).unwrap();
    assert_eq!(dot.cols(), 1);
}

#[test]
fn zip_package_and_lazy_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ok.richmicro");
    zip(
        &path,
        &[
            Entry::File("manifest.json", manifest_bytes(&manifest("ok"))),
            Entry::Deflated("static.png", png(16, 16)),
        ],
    );
    let asset = load_package(&path, Layer::User, &limits()).unwrap();
    assert!(matches!(
        &asset.origin().location,
        Some(PackageLocation::Archive { prefix, .. }) if prefix.is_empty()
    ));
    let image = asset.variants().static_image.clone().unwrap();
    assert_eq!(asset.read_variant(&image, &limits()).unwrap(), png(16, 16));
}

fn rejects(manifest: serde_json::Value, files: &[(&str, Vec<u8>)]) -> MicroError {
    let dir = tempfile::tempdir().unwrap();
    package_dir(dir.path(), &manifest, files);
    load_package(dir.path(), Layer::User, &limits()).unwrap_err()
}

#[test]
fn malformed_manifests() {
    let image = || vec![("static.png", png(16, 16))];
    let with = |key: &str, value: serde_json::Value| {
        let mut m = manifest("ok");
        m[key] = value;
        m
    };
    let without = |key: &str| {
        let mut m = manifest("ok");
        m.as_object_mut().unwrap().remove(key);
        m
    };
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (
            with("schema_version", json!(2)),
            "schema_version 2 needs a newer reader; this release reads 1",
        ),
        (
            with("schema_version", json!(0)),
            "schema_version 0 needs an older reader",
        ),
        (
            with("schema_version", json!("1")),
            "unsupported schema_version",
        ),
        (without("schema_version"), "missing schema_version"),
        (without("alt"), "missing \"alt\""),
        (with("alt", json!("   ")), "alt text is required"),
        (with("name", json!("Bad Name")), "invalid micro asset name"),
        (
            with("size", json!("2x3")),
            "size 2x3 is larger than this release's 4x2; the package needs a newer reader",
        ),
        (
            with("size", json!({"cols": 2, "rows": 3})),
            "needs a newer reader",
        ),
        (with("size", json!("5x2")), "needs a newer reader"),
        (with("size", json!("9x1")), "needs a newer reader"),
        (with("size", json!("9999x1")), "write columns x rows"),
        (with("size", json!("2x0")), "at least 1"),
        (with("size", json!(2)), "size must be"),
        (
            with("fallback", json!({"text": "TOOLONG"})),
            "must fit 2 columns",
        ),
        (with("fallback", json!({"text": "a b"})), "whitespace"),
        (
            with("kind", json!("moving")),
            "kind \"moving\" is not \"static\" or \"animated\"; the package needs a newer reader",
        ),
        (
            with("kind", json!("animated")),
            "animated but has no animation",
        ),
        (with("aliases", json!("ok")), "list of strings"),
        (without("static"), "missing \"static\""),
        (
            with("static", json!("../static.png")),
            "leads out of the package",
        ),
        (with("static", json!("/etc/passwd")), "absolute"),
        (with("static", json!("missing.png")), "missing.png"),
    ];
    for (manifest, expected) in cases {
        let error = rejects(manifest.clone(), &image()).to_string();
        assert!(error.contains(expected), "{manifest}: {error}");
    }
    // Not JSON, not an object.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("manifest.json"), "{nope").unwrap();
    let error = load_package(dir.path(), Layer::User, &limits()).unwrap_err();
    assert!(error.to_string().contains("invalid JSON"), "{error}");
    std::fs::write(dir.path().join("manifest.json"), "[1]").unwrap();
    assert!(load_package(dir.path(), Layer::User, &limits()).is_err());
}

#[test]
fn unknown_keys_are_ignored_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = manifest("ok");
    m["colour"] = json!("red");
    m["frame_ms"] = json!(80);
    m["fallback"]["glyph"] = json!("x");
    package_dir(dir.path(), &m, &[("static.png", png(16, 16))]);
    let asset = load_package(dir.path(), Layer::User, &limits()).unwrap();
    assert_eq!(
        asset.ignored_keys(),
        ["colour", "frame_ms", "fallback.glyph"]
    );
    // A pack's unknown keys too.
    let pack = tempfile::tempdir().unwrap();
    simple_package(&pack.path().join("a"), "a");
    std::fs::write(
        pack.path().join("pack.json"),
        serde_json::to_vec(&json!({
            "schema_version": 1, "name": "p", "packages": ["a"], "homepage": "x"
        }))
        .unwrap(),
    )
    .unwrap();
    let loaded = load_pack(pack.path(), Layer::User, &limits()).unwrap();
    assert_eq!(loaded.ignored_keys, ["homepage"]);
    assert_eq!(loaded.assets.len(), 1);
}

#[test]
fn a_newer_value_refuses_only_its_package() {
    let pack = tempfile::tempdir().unwrap();
    simple_package(&pack.path().join("a"), "a");
    let mut newer = manifest("b");
    newer["kind"] = json!("vector");
    package_dir(
        &pack.path().join("b"),
        &newer,
        &[("static.png", png(16, 16))],
    );
    std::fs::write(
        pack.path().join("pack.json"),
        serde_json::to_vec(&json!({"schema_version": 1, "name": "p", "packages": ["a", "b"]}))
            .unwrap(),
    )
    .unwrap();
    let loaded = load_pack(pack.path(), Layer::User, &limits()).unwrap();
    assert_eq!(loaded.assets.len(), 1);
    assert_eq!(loaded.rejected.len(), 1);
    assert!(matches!(
        loaded.rejected[0].1,
        MicroError::NeedsNewerReader(_)
    ));
    // A pack index of a newer schema refuses the pack.
    std::fs::write(
        pack.path().join("pack.json"),
        serde_json::to_vec(&json!({"schema_version": 2, "name": "p", "packages": ["a"]})).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        load_pack(pack.path(), Layer::User, &limits()),
        Err(MicroError::UnsupportedSchema { found: 2, .. })
    ));
}

#[test]
fn images_are_checked_by_header() {
    let error = rejects(manifest("ok"), &[("static.png", b"not an image".to_vec())]);
    assert!(matches!(error, MicroError::Image(_)), "{error}");
    // A still PNG is not an animation, and an animation is not a static image.
    let mut m = manifest("ok");
    m["animation"] = json!("a.png");
    let error = rejects(m, &[("static.png", png(16, 16)), ("a.png", png(16, 16))]);
    assert!(error.to_string().contains("GIF, APNG or WebP"), "{error}");
    let error = rejects(manifest("ok"), &[("static.png", gif(16, 16, 2))]);
    assert!(error.to_string().contains("is animated"), "{error}");
}

#[test]
fn hostile_dimensions_frames_and_decoded_size() {
    // A decompression bomb by its header: a 20000x20000 PNG of a few bytes.
    let error = rejects(manifest("ok"), &[("static.png", png(20_000, 20_000))]);
    assert!(matches!(error, MicroError::Limit(_)), "{error}");
    assert!(error.to_string().contains("20000x20000"), "{error}");

    let mut m = manifest("ok");
    m["animation"] = json!("a.gif");
    let error = rejects(
        m.clone(),
        &[("static.png", png(16, 16)), ("a.gif", gif(16, 16, 500))],
    );
    assert!(
        error.to_string().contains("more than 240 frames"),
        "{error}"
    );

    // Frames in a sequence count too.
    let mut m2 = manifest("ok");
    let frames: Vec<String> = (0..241).map(|i| format!("f/{i}.png")).collect();
    m2["frames"] = json!(frames);
    let error = rejects(m2, &[("static.png", png(16, 16))]);
    assert!(
        error.to_string().contains("more than 240 frames"),
        "{error}"
    );

    // Decoded bytes: 200 frames of 256x256 RGBA is 52 MB.
    let error = rejects(
        m,
        &[("static.png", png(16, 16)), ("a.gif", gif(256, 256, 200))],
    );
    assert!(error.to_string().contains("bytes decoded"), "{error}");
}

#[test]
fn oversized_files_and_manifests() {
    let dir = tempfile::tempdir().unwrap();
    let tight = PackageLimits {
        max_file_bytes: 1000,
        max_manifest_bytes: 100,
        ..PackageLimits::default()
    };
    let mut big = png(16, 16);
    big.resize(5000, 0);
    package_dir(dir.path(), &manifest("ok"), &[("static.png", big)]);
    let error = load_package(dir.path(), Layer::User, &tight).unwrap_err();
    assert!(matches!(error, MicroError::Limit(_)), "{error}");

    let mut m = manifest("ok");
    m["author"] = json!("x".repeat(200));
    package_dir(dir.path(), &m, &[("static.png", png(16, 16))]);
    let error = load_package(dir.path(), Layer::User, &tight).unwrap_err();
    assert!(
        error.to_string().contains("larger than 100 bytes"),
        "{error}"
    );
}

fn zip_rejects(entries: &[Entry<'_>], limits: &PackageLimits) -> MicroError {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hostile.richmicro");
    zip(&path, entries);
    load_package(&path, Layer::User, limits).unwrap_err()
}

#[test]
fn zip_slip_absolute_and_links_are_refused() {
    let m = || Entry::File("manifest.json", manifest_bytes(&manifest("ok")));
    let image = || Entry::File("static.png", png(16, 16));
    for (name, why) in [
        ("../evil.png", "leads out"),
        ("a/../../evil.png", "leads out"),
        ("/abs.png", "absolute"),
        ("C:/win.png", "colons"),
        ("a\\b.png", "backslashes"),
    ] {
        let error = zip_rejects(&[m(), image(), Entry::File(name, vec![1])], &limits());
        assert!(
            matches!(error, MicroError::UnsafePath(_)),
            "{name}: {error}"
        );
        assert!(error.to_string().contains(why), "{name}: {error}");
    }
    let error = zip_rejects(
        &[m(), image(), Entry::Symlink("link.png", "/etc/passwd")],
        &limits(),
    );
    assert!(error.to_string().contains("symbolic link"), "{error}");
    // One name twice, once as a folder.
    let error = zip_rejects(
        &[m(), image(), Entry::File("x", vec![1]), Entry::Dir("x/")],
        &limits(),
    );
    assert!(error.to_string().contains("appears twice"), "{error}");
}

#[test]
fn zip_bombs_and_entry_counts() {
    let m = || Entry::File("manifest.json", manifest_bytes(&manifest("ok")));
    // 4 MiB of zeros deflates to a few KiB: refused by its declared size.
    let error = zip_rejects(
        &[
            m(),
            Entry::File("static.png", png(16, 16)),
            Entry::Deflated("pad.bin", vec![0; 4 << 20]),
        ],
        &limits(),
    );
    assert!(matches!(error, MicroError::Limit(_)), "{error}");

    // Many entries.
    let names: Vec<String> = (0..20).map(|i| format!("x{i}")).collect();
    let mut entries = vec![m(), Entry::File("static.png", png(16, 16))];
    entries.extend(names.iter().map(|n| Entry::File(n, vec![0])));
    let few = PackageLimits {
        max_entries: 10,
        ..PackageLimits::default()
    };
    let error = zip_rejects(&entries, &few);
    assert!(
        error.to_string().contains("more than 10 entries"),
        "{error}"
    );

    // The archive itself.
    let small = PackageLimits {
        max_archive_bytes: 100,
        ..PackageLimits::default()
    };
    let error = zip_rejects(&[m(), Entry::File("static.png", png(16, 16))], &small);
    assert!(
        error.to_string().contains("larger than 100 bytes"),
        "{error}"
    );

    // Total uncompressed bytes read from one archive.
    let total = PackageLimits {
        max_total_bytes: 150,
        ..PackageLimits::default()
    };
    let error = zip_rejects(&[m(), Entry::File("static.png", png(16, 16))], &total);
    assert!(matches!(error, MicroError::Limit(_)), "{error}");

    // Not a zip at all.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("junk.richmicro");
    std::fs::write(&path, b"PK\x03\x04 but not really").unwrap();
    assert!(load_package(&path, Layer::User, &limits()).is_err());
}

#[cfg(unix)]
#[test]
fn directory_links_out_of_the_package_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.png");
    std::fs::write(&outside, png(16, 16)).unwrap();
    let package = dir.path().join("pkg");
    package_dir(&package, &manifest("ok"), &[]);
    std::os::unix::fs::symlink(&outside, package.join("static.png")).unwrap();
    let error = load_package(&package, Layer::User, &limits()).unwrap_err();
    assert!(matches!(error, MicroError::UnsafePath(_)), "{error}");

    // A link that stays inside is fine.
    std::fs::remove_file(package.join("static.png")).unwrap();
    std::fs::write(package.join("real.png"), png(16, 16)).unwrap();
    std::os::unix::fs::symlink(package.join("real.png"), package.join("static.png")).unwrap();
    assert!(load_package(&package, Layer::User, &limits()).is_ok());
}

#[test]
fn packs_from_directories_and_archives() {
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("status");
    simple_package(&pack.join("ok"), "status/ok");
    // A package archive inside a pack directory.
    zip(
        &pack.join("warn.richmicro"),
        &[
            Entry::File("manifest.json", manifest_bytes(&manifest("status/warn"))),
            Entry::File("static.png", png(16, 16)),
        ],
    );
    // A broken one does not sink the pack.
    let mut bad = manifest("status/bad");
    bad["schema_version"] = json!(9);
    package_dir(&pack.join("bad"), &bad, &[("static.png", png(16, 16))]);
    std::fs::write(
        pack.join("pack.json"),
        json!({
            "schema_version": 1, "name": "status", "version": "1.0.0",
            "packages": ["ok", "warn.richmicro", "bad", "../escape", "missing"],
        })
        .to_string(),
    )
    .unwrap();
    let loaded = load_pack(&pack, Layer::User, &limits()).unwrap();
    assert_eq!(loaded.name, "status");
    let names: Vec<&str> = loaded.assets.iter().map(|a| a.name()).collect();
    assert_eq!(names, ["status/ok", "status/warn"]);
    assert!(
        loaded
            .assets
            .iter()
            .all(|a| a.origin().pack.as_deref() == Some("status"))
    );
    let rejected: Vec<&str> = loaded.rejected.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(rejected, ["bad", "../escape", "missing"]);
    assert!(matches!(loaded.rejected[1].1, MicroError::UnsafePath(_)));

    // The same pack as one archive, packages as folders.
    let archive = dir.path().join("status.zip");
    zip(
        &archive,
        &[
            Entry::File(
                "pack.json",
                json!({"schema_version": 1, "name": "status", "packages": ["ok"]})
                    .to_string()
                    .into_bytes(),
            ),
            Entry::Dir("ok/"),
            Entry::File("ok/manifest.json", manifest_bytes(&manifest("status/ok"))),
            Entry::File("ok/static.png", png(16, 16)),
        ],
    );
    match load(&archive, Layer::User, &limits()).unwrap() {
        Loaded::Pack(pack) => {
            assert_eq!(pack.assets.len(), 1);
            let asset = &pack.assets[0];
            let image = asset.variants().static_image.clone().unwrap();
            assert_eq!(asset.read_variant(&image, &limits()).unwrap(), png(16, 16));
        }
        Loaded::Package(_) => panic!("expected a pack"),
    }

    // A bad pack index.
    std::fs::write(
        pack.join("pack.json"),
        r#"{"schema_version": 1, "name": "Bad"}"#,
    )
    .unwrap();
    assert!(load_pack(&pack, Layer::User, &limits()).is_err());
}

#[test]
fn neither_package_nor_pack() {
    let dir = tempfile::tempdir().unwrap();
    let error = load(dir.path(), Layer::User, &limits()).unwrap_err();
    assert!(
        error.to_string().contains("no manifest.json or pack.json"),
        "{error}"
    );
}

#[test]
fn control_characters_in_manifest_and_pack_strings_are_refused() {
    // Release-test audit A, F1: a manifest or pack string reaches the
    // terminal through `rich micro show`, `packs` and the loading warnings,
    // so none may hold a C0 or C1 control or DEL.
    let image = || vec![("static.png", png(16, 16))];
    let evil = "\u{1b}]0;PWNED\u{7}\u{1b}[31mRED";
    for key in ["version", "license", "author"] {
        for value in [evil, "1\u{1b}[2J", "a\u{7f}", "a\u{9b}2J", "a\u{85}"] {
            let mut m = manifest("ok");
            m[key] = json!(value);
            let error = rejects(m, &image()).to_string();
            assert!(error.contains("control"), "{key}={value:?}: {error}");
        }
    }
    let mut m = manifest("ok");
    m["static"] = json!("s\u{1b}[2J.png");
    let error = rejects(m, &[("s\u{1b}[2J.png", png(16, 16))]);
    assert!(matches!(error, MicroError::UnsafePath(_)), "{error}");

    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("evil");
    simple_package(&pack.join("good"), "evil/good");
    for key in ["version", "description", "license", "author"] {
        let mut index = json!({"schema_version": 1, "name": "evil", "packages": ["good"]});
        index[key] = json!(evil);
        std::fs::write(pack.join("pack.json"), index.to_string()).unwrap();
        let error = load_pack(&pack, Layer::User, &limits()).unwrap_err();
        assert!(error.to_string().contains("control"), "{key}: {error}");
    }
    // A package entry naming a control character is refused as unsafe; the
    // rest of the pack still loads.
    std::fs::write(
        pack.join("pack.json"),
        json!({"schema_version": 1, "name": "evil", "packages": ["good", evil]}).to_string(),
    )
    .unwrap();
    let loaded = load_pack(&pack, Layer::User, &limits()).unwrap();
    assert_eq!(loaded.assets.len(), 1);
    assert!(
        matches!(loaded.rejected[0].1, MicroError::UnsafePath(_)),
        "{:?}",
        loaded.rejected
    );
}

#[test]
fn package_files_are_checked_again_when_read_to_draw() {
    let dir = tempfile::tempdir().unwrap();
    simple_package(dir.path(), "ok");
    let asset = load_package(dir.path(), Layer::User, &limits()).unwrap();
    let image = asset.variants().static_image.clone().unwrap();
    assert!(asset.read_variant(&image, &limits()).is_ok());
    let file = dir.path().join("static.png");
    // Larger than the limits since it was loaded.
    std::fs::write(&file, png(20_000, 20_000)).unwrap();
    let error = asset.read_variant(&image, &limits()).unwrap_err();
    assert!(matches!(error, MicroError::Limit(_)), "{error}");
    // Another format since it was loaded.
    std::fs::write(&file, gif(16, 16, 1)).unwrap();
    let error = asset.read_variant(&image, &limits()).unwrap_err();
    assert!(error.to_string().contains("was png"), "{error}");
    // Moving where it was still.
    std::fs::write(&file, gif(16, 16, 3)).unwrap();
    assert!(asset.read_variant(&image, &limits()).is_err());
    // Not an image a package may hold at all.
    std::fs::write(&file, b"\xff\xd8\xff\xe0 a JPEG").unwrap();
    assert!(matches!(
        asset.read_variant(&image, &limits()),
        Err(MicroError::Image(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_fifo_in_a_package_is_refused_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    simple_package(dir.path(), "ok");
    let asset = load_package(dir.path(), Layer::User, &limits()).unwrap();
    let image = asset.variants().static_image.clone().unwrap();
    let file = dir.path().join("static.png");
    std::fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    if !made.is_ok_and(|status| status.success()) {
        return; // no mkfifo here
    }
    // Neither loading nor reading to draw waits for a writer.
    assert!(load_package(dir.path(), Layer::User, &limits()).is_err());
    assert!(asset.read_variant(&image, &limits()).is_err());
    let archive = dir.path().join("pipe.richmicro");
    let made = std::process::Command::new("mkfifo").arg(&archive).status();
    assert!(made.unwrap().success());
    assert!(load(&archive, Layer::User, &limits()).is_err());
}

#[test]
fn text_refuses_format_characters_too() {
    let image = || vec![("static.png", png(16, 16))];
    for value in [
        "a\u{202e}b",
        "\u{2066}x\u{2069}",
        "x\u{200b}y",
        "\u{feff}v",
        "a\u{61c}",
    ] {
        for key in ["version", "license", "author", "alt"] {
            let mut m = manifest("ok");
            m[key] = json!(value);
            let error = rejects(m, &image()).to_string();
            assert!(
                error.contains("format character"),
                "{key}={value:?}: {error}"
            );
        }
        let mut m = manifest("ok");
        m["fallback"] = json!({"text": format!("o{value}")});
        let error = rejects(m, &image()).to_string();
        assert!(error.contains("control or format characters"), "{error}");
        let mut index = json!({"schema_version": 1, "name": "p", "packages": []});
        index["description"] = json!(value);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pack.json"), index.to_string()).unwrap();
        assert!(load_pack(dir.path(), Layer::User, &limits()).is_err());
    }
    // Emoji keep what they are made of.
    let mut m = manifest("ok");
    m["fallback"] = json!({"emoji": "👨\u{200d}👩\u{200d}👧"});
    rejects_not(m.clone(), &image());
    m["fallback"] = json!({"emoji": "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}"});
    rejects_not(m, &image());
    // A path naming a format character is unsafe.
    let mut m = manifest("ok");
    m["static"] = json!("s\u{202e}gnp.png");
    assert!(matches!(
        rejects(m, &[("s\u{202e}gnp.png", png(16, 16))]),
        MicroError::UnsafePath(_)
    ));
}

fn rejects_not(manifest: serde_json::Value, files: &[(&str, Vec<u8>)]) {
    let dir = tempfile::tempdir().unwrap();
    package_dir(dir.path(), &manifest, files);
    load_package(dir.path(), Layer::User, &limits()).unwrap();
}

#[test]
fn code_built_assets_follow_the_same_text_rules() {
    let asset = rich_micro::MicroAsset::new("ok", "alt").unwrap();
    assert!(asset.clone().with_version("1.0\u{202e}").is_err());
    assert!(asset.clone().with_license("MIT\u{1b}[2J").is_err());
    assert!(asset.clone().with_author("a\u{200b}b").is_err());
    assert_eq!(asset.with_author("Ana").unwrap().author(), Some("Ana"));
}

#[test]
fn errors_and_records_show_controls_and_keep_the_raw_text() {
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("p");
    simple_package(&pack.join("good"), "p/good");
    let evil = "bad\u{1b}]0;title\u{7}\u{202e}";
    std::fs::write(
        pack.join("pack.json"),
        json!({"schema_version": 1, "name": "p", "packages": ["good", evil]}).to_string(),
    )
    .unwrap();
    let (_, report) = rich_micro::MicroRegistry::load(
        &rich_micro::MicroRoots {
            user: Some(dir.path().to_path_buf()),
            ..rich_micro::MicroRoots::default()
        },
        &limits(),
    );
    let rejected = &report.rejected[0];
    // The typed field keeps the entry as it was written.
    assert_eq!(rejected.package.as_deref(), Some(evil));
    // Shown, every control and format character is visible.
    for shown in [rejected.to_string(), rejected.error.to_string()] {
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
        assert!(!shown.contains('\u{7}'), "{shown:?}");
        assert!(!shown.contains('\u{202e}'), "{shown:?}");
    }
    assert!(rejected.to_string().contains("\\u{202E}"));

    // An error naming a file shows its name's controls, and keeps the raw
    // path in its message field.
    let error = MicroError::Io(format!("{evil}: no such file"));
    assert!(!error.to_string().contains('\u{1b}'));
    assert!(matches!(&error, MicroError::Io(raw) if raw.contains('\u{1b}')));
}

#[test]
fn directory_packages_and_layers_are_bounded_in_all() {
    // A directory package's files together, as an archive's are.
    let dir = tempfile::tempdir().unwrap();
    let mut m = manifest("ok");
    let frames: Vec<String> = (0..8).map(|i| format!("f/{i}.png")).collect();
    m["frames"] = json!(frames);
    let mut files = vec![("static.png".to_string(), png(16, 16))];
    for frame in &frames {
        let mut big = png(16, 16);
        big.resize(1000, 0);
        files.push((frame.clone(), big));
    }
    let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    package_dir(dir.path(), &m, &files);
    let tight = PackageLimits {
        max_total_bytes: 4000,
        ..PackageLimits::default()
    };
    let error = load_package(dir.path(), Layer::User, &tight).unwrap_err();
    assert!(
        error.to_string().contains("more than 4000 bytes"),
        "{error}"
    );
    assert!(load_package(dir.path(), Layer::User, &limits()).is_ok());

    // A layer: at most so many entries, and so many bytes in all.
    let layer = tempfile::tempdir().unwrap();
    for i in 0..5 {
        simple_package(&layer.path().join(format!("p{i}")), &format!("p{i}"));
    }
    let few = PackageLimits {
        max_layer_packages: 3,
        ..PackageLimits::default()
    };
    let mut registry = rich_micro::MicroRegistry::new();
    let mut report = rich_micro::LoadReport::default();
    registry.load_dir(Layer::User, layer.path(), &few, &mut report);
    assert_eq!(registry.layer(Layer::User).count(), 3);
    assert_eq!(report.rejected.len(), 1);
    assert!(report.rejected[0].error.to_string().contains("more than 3"));

    let small = PackageLimits {
        max_layer_bytes: 400,
        ..PackageLimits::default()
    };
    let mut registry = rich_micro::MicroRegistry::new();
    let mut report = rich_micro::LoadReport::default();
    registry.load_dir(Layer::User, layer.path(), &small, &mut report);
    assert!(registry.layer(Layer::User).count() < 5);
    assert!(
        report
            .rejected
            .iter()
            .any(|r| r.error.to_string().contains("more than 400 bytes in all")),
        "{:?}",
        report.rejected
    );
}

#[test]
fn the_default_entry_limit_holds_a_large_pack_and_no_more() {
    // 4,096 entries: a pack of 1,024 packages of four entries each fits one
    // archive; one more entry is refused before any is read.
    let m = || Entry::File("manifest.json", manifest_bytes(&manifest("ok")));
    let names: Vec<String> = (0..4095).map(|i| format!("f/{i}")).collect();
    let mut entries = vec![m()];
    entries.extend(names.iter().map(|n| Entry::File(n, Vec::new())));
    // The manifest names a missing image: what matters is that the archive
    // is opened, not refused for its size.
    let error = zip_rejects(&entries, &limits());
    assert!(!matches!(error, MicroError::Limit(_)), "{error}");
    let more = "f/extra".to_string();
    entries.push(Entry::File(&more, Vec::new()));
    let error = zip_rejects(&entries, &limits());
    assert!(
        error.to_string().contains("more than 4096 entries"),
        "{error}"
    );
}
