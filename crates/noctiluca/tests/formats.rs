//! The formats Noctiluca promises for 1.x (`docs/formats/`, the config
//! guide): `config.toml` and `bookmarks.toml` as 0.1 writes them load with
//! no warning, and `--dump json`'s keys. A key may be added in a minor;
//! none is removed: update the document and these lists together.

use std::path::Path;

use noctiluca::bookmarks::Bookmarks;
use noctiluca::config::{Config, Destination, View};
use noctiluca::dump::{Format, dump};
use noctiluca::model::{Revisions, build};
use serde_json::Value;

fn formats() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/formats")
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn a_config_of_0_1_loads_with_no_warning() {
    let config = Config::load(Some(&formats().join("config-1.toml"))).unwrap();
    assert!(config.warnings().is_empty(), "{:?}", config.warnings());
    assert_eq!(config.view(), View::Projection);
    // The sample in the crate stays loadable too.
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.sample.toml");
    let sample = Config::load(Some(&sample)).unwrap();
    assert!(sample.warnings().is_empty(), "{:?}", sample.warnings());
}

#[test]
fn unknown_keys_and_values_warn_and_keep_the_defaults() {
    let config = Config::parse(
        "[media]\nimages = \"hologram\"\nfps = 12\n[future]\nx = 1\n[startup]\nnew_key = true\n",
    )
    .unwrap();
    assert_eq!(config.warnings().len(), 3, "{:?}", config.warnings());
    assert_eq!(config.images(), noctiluca::config::Images::Auto);
    assert_eq!(config.fps(), 12);
    // Not TOML: an error with its line.
    match Config::parse("[media]\nfps = = 3\n") {
        Err(noctiluca::Error::Config { line, .. }) => assert_eq!(line, Some(2)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn bookmarks_of_0_1_load() {
    let marks = Bookmarks::load(&formats().join("bookmarks-1.toml")).unwrap();
    assert_eq!(marks.items().len(), 3);
    assert_eq!(marks.items()[1].keyword.as_deref(), Some("d"));
    let config = Config::default();
    assert_eq!(
        config.destination("d serde", "about:blank", marks.items()),
        Destination::Keyword("https://docs.rs/serde".into())
    );
}

#[test]
fn dump_json_keeps_its_schema_and_keys() {
    let snapshot = noctiluca::__private::testing::snapshot_file(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/form.json"),
    )
    .unwrap();
    let page = build(&snapshot, &mut Revisions::new());
    let json: Value = serde_json::from_str(&dump(&page, Format::Json)).unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(
        keys(&json),
        [
            "blocks",
            "controls",
            "media",
            "schema",
            "title",
            "truncated",
            "url"
        ]
    );
    let control = &json["controls"][0];
    for key in [
        "checked", "disabled", "group", "href", "name", "options", "rect", "role", "value",
    ] {
        assert!(control.get(key).is_some(), "{key} in {control}");
    }
    let block = &json["blocks"][0];
    for key in ["kind", "quote", "rect", "text"] {
        assert!(block.get(key).is_some(), "{key} in {block}");
    }
}
