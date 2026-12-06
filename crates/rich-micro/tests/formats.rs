//! The `.richmicro` format promise (#955 item 3, `docs/formats/richmicro.md`).
//!
//! Every fixture under `tests/fixtures/formats/v1/` was written for schema 1
//! and **must load forever** in 1.x: never regenerate one in a minor. A
//! change that makes one fail is a break of the format, not of the test.

mod common;

use std::time::Duration;

use common::*;
use rich_art::Raster;
use rich_art::graphics::AnimationFrame;
use rich_micro::create::PackageSpec;
use rich_micro::package::{Loaded, SCHEMA_VERSION, SCHEMA_VERSIONS, load, load_pack, load_package};
use rich_micro::pipeline::Pipeline;
use rich_micro::{
    AssetKind, CellSize, ImageFormat, Layer, MicroRegistry, MicroRoots, PackageLimits,
};

fn v1() -> std::path::PathBuf {
    fixtures().join("formats/v1")
}

#[test]
fn schema_1_is_read_and_written() {
    assert!(SCHEMA_VERSIONS.contains(&1));
    assert_eq!(SCHEMA_VERSION, 1);
}

#[test]
fn a_package_using_every_key_loads_as_a_directory_and_an_archive() {
    for path in [v1().join("every-key"), v1().join("every-key.richmicro")] {
        let asset = load_package(&path, Layer::User, &PackageLimits::default())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(asset.name(), "formats/every-key");
        assert_eq!(asset.kind(), AssetKind::Animated);
        assert_eq!(asset.size(), CellSize::default());
        assert_eq!(asset.alt(), "ring of dots turning");
        assert_eq!(asset.fallback().emoji.as_deref(), Some("⏳"));
        assert_eq!(asset.fallback().text.as_deref(), Some(".."));
        assert_eq!(asset.aliases(), ["formats/all", "every-key"]);
        assert_eq!(asset.version(), Some("1.0.0"));
        assert_eq!(asset.license(), Some("MIT"));
        assert_eq!(asset.author(), Some("rs-rich-cli contributors"));
        assert!(asset.ignored_keys().is_empty());
        let variants = asset.variants();
        assert_eq!(
            variants.static_image.as_ref().unwrap().info.format,
            ImageFormat::Png
        );
        assert_eq!(
            variants.animation.as_ref().unwrap().info.format,
            ImageFormat::Gif
        );
        assert_eq!(variants.frames.len(), 2);
        for image in variants.iter() {
            asset
                .read_variant(image, &PackageLimits::default())
                .unwrap();
        }
    }
}

#[test]
fn packs_load_as_a_directory_and_an_archive() {
    let pack = load_pack(&v1().join("pack"), Layer::User, &PackageLimits::default()).unwrap();
    assert_eq!(pack.name, "formats");
    assert_eq!(pack.version.as_deref(), Some("1.0.0"));
    assert!(pack.rejected.is_empty(), "{:?}", pack.rejected);
    assert!(pack.ignored_keys.is_empty());
    let mut names: Vec<&str> = pack.assets.iter().map(|a| a.name()).collect();
    names.sort_unstable();
    assert_eq!(names, ["formats/folder", "status/warning"]);
    let folder = pack.assets.iter().find(|a| a.name() == "formats/folder");
    assert_eq!(folder.unwrap().size(), CellSize::new(1, 1).unwrap());

    match load(
        &v1().join("pack.richmicro"),
        Layer::User,
        &PackageLimits::default(),
    )
    .unwrap()
    {
        Loaded::Pack(pack) => {
            assert_eq!(pack.name, "archived");
            assert!(pack.rejected.is_empty(), "{:?}", pack.rejected);
            assert_eq!(pack.assets.len(), 2);
        }
        Loaded::Package(_) => panic!("pack.richmicro is a pack"),
    }
}

#[test]
fn the_committed_fixtures_and_the_builtin_set_load() {
    // The older fixtures and the built-in packs are format fixtures too.
    let (registry, report) = MicroRegistry::load(
        &MicroRoots {
            builtin_set: true,
            builtin: Some(fixtures().join("builtin")),
            ..MicroRoots::default()
        },
        &PackageLimits::default(),
    );
    assert!(report.rejected.is_empty(), "{:?}", report.rejected);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    for name in ["status/check", "status/success", "fun/campfire"] {
        registry.require(name).unwrap();
    }
}

/// The manifest `create` writes for this spec, as 1.0 wrote it. A change
/// here is a change of what `create` writes; it must still read in 1.0.
#[test]
fn create_writes_the_manifest_1_0_wrote() {
    let frame = |c: u8| AnimationFrame {
        image: Raster::filled(16, 16, [c, 160, 0, 255]),
        delay: Duration::from_millis(100),
    };
    let processed = Pipeline::new(CellSize::default()).process_frames(&[frame(0), frame(200)]);
    let spec = PackageSpec::new("formats/created", "a green square blinking")
        .emoji("✅")
        .text("ok")
        .alias("created")
        .version("1.0.0")
        .license("MIT")
        .author("rs-rich-cli contributors");
    let written = spec.manifest(&processed);
    let path = v1().join("created/manifest.json");
    if std::env::var_os("RICH_MICRO_BLESS").is_some() {
        std::fs::write(&path, &written).unwrap();
    }
    let expected = std::fs::read(&path).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&written),
        String::from_utf8_lossy(&expected)
    );
}
