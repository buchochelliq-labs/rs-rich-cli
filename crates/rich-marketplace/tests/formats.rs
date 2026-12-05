//! One golden document per format the crate reads or writes, in
//! `tests/formats/`, pinning the compatibility promise in the crate docs
//! ("The formats and what each promises"): each is read back as written,
//! and the two the crate writes (the lockfile and `agents.json`) are
//! written back byte for byte. A change that breaks one of these is a
//! format change: a new schema version, read beside the old one.
//!
//! The signed documents are signed with the test keys in
//! `tests/fixtures/keys`. To write them again (only for a deliberate
//! format change):
//!
//! ```bash
//! cargo test -p rs-rich-marketplace --test formats -- --ignored write_the_golden_documents
//! ```

mod support;

use std::path::PathBuf;

use rich_marketplace::semver::Version;
use rich_marketplace::{
    AGENTS_FILE_NAME, AgentList, INDEX_COMMENT_PREFIX, KEYS_COMMENT_PREFIX, Kind, LOCKFILE_NAME,
    Lockfile, Request, Requires, Rotation, RotationKind, Tier, resolve, verify_index,
};
use serde_json::json;
use support::*;

const SERIAL: u64 = 7;

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/formats")
        .join(name)
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(golden(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn text(name: &str) -> String {
    String::from_utf8(read(name)).unwrap()
}

/// The golden documents, by path under `tests/formats/`.
fn documents() -> Vec<(&'static str, Vec<u8>)> {
    let pretty = |value: serde_json::Value| {
        let mut text = serde_json::to_string_pretty(&value).unwrap();
        text.push('\n');
        text.into_bytes()
    };
    let solarized = pretty(json!({
        "schema_version": 1,
        "id": "solarized",
        "kind": "theme",
        "name": "Solarized",
        "description": "Solarized styles.",
        "tier": "community",
        "license": "MIT",
        "repository": "https://github.com/example/rich-solarized",
        "versions": [{
            "version": "1.2.0",
            "published": "2026-10-15",
            "requires": {"theme_format": 1},
            "artifact": {"url": format!("{BASE}/solarized.ini"), "sha256": sha256(THEME), "size": THEME.len()},
            "capabilities": [{"kind": "theme", "name": "solarized"}],
            "permissions": []
        }]
    }));
    let lumis = pretty(json!({
        "schema_version": 2,
        "id": "lumis",
        "kind": "crate",
        "name": "lumis highlighter",
        "description": "Highlights code with lumis's tree-sitter grammars.",
        "tier": "official",
        "license": "MIT",
        "repository": "https://github.com/buchochelliq-labs/rs-rich-cli",
        "crate": {"name": "rs-rich-lumis"},
        "versions": [{
            "version": "0.1.0",
            "published": "2026-12-05",
            "requires": {"plugin_api": "^0.1.0"},
            "artifact": {
                "url": "https://static.crates.io/crates/rs-rich-lumis/rs-rich-lumis-0.1.0.crate",
                "sha256": "3f1c9a2b7d4e8f6a0b5c9d2e7f1a4b8c6d0e3f9a2b5c8d1e4f7a0b3c6d9e2f5a",
                "size": 19840
            },
            "capabilities": [{"kind": "code-highlighter", "name": "lumis"}],
            "permissions": ["native-code"]
        }]
    }));
    let index = pretty(json!({
        "schema_version": 1,
        "serial": SERIAL,
        "generated": "2026-10-01T00:00:00Z",
        "expires": "2026-11-01T00:00:00Z",
        "listings": {
            "lumis": {"path": "packages/lumis.json", "sha256": sha256(&lumis)},
            "solarized": {"path": "packages/solarized.json", "sha256": sha256(&solarized)}
        }
    }));
    let signature = sign_index(&pair("gen1-main"), &index, SERIAL).into_bytes();
    let keys_2 = keys_json(2, &pair("gen2-main"), &pair("gen2-backup"), &[]);
    let comment = format!("{KEYS_COMMENT_PREFIX}2");
    let main = pair("gen1-main").sign(&keys_2, &comment).into_bytes();
    let backup = pair("gen1-backup").sign(&keys_2, &comment).into_bytes();
    let lockfile = Lockfile::parse(
        pretty(json!({
            "schema_version": 1,
            "packages": {
                "shout": {
                    "kind": "wasm-plugin", "version": "0.2.0", "tier": "community",
                    "url": format!("{BASE}/shout-0.2.0.wasm"), "sha256": sha256(&shout_wasm("0.2.0")),
                    "size": shout_wasm("0.2.0").len(), "index_serial": SERIAL,
                    "path": "shout/shout-0.2.0.wasm"
                },
                "solarized": {
                    "kind": "theme", "version": "1.2.0", "tier": "community",
                    "url": format!("{BASE}/solarized.ini"), "sha256": sha256(THEME),
                    "size": THEME.len(), "index_serial": SERIAL, "path": "solarized/solarized-1.2.0.ini"
                }
            }
        }))
        .as_slice(),
    )
    .unwrap()
    .to_json()
    .into_bytes();
    let agents = AgentList::parse(&pretty(json!({
        "schema_version": 1,
        "agents": [{
            "id": "echo-agent", "name": "Echo Agent", "description": "Echoes what it is sent.",
            "tier": "community", "version": "1.4.0", "command": "echo-agent", "args": ["--acp"],
            "env": ["ECHO_AGENT_API_KEY"], "install": "npm install -g @example/echo-agent",
            "homepage": "https://example.com/echo-agent"
        }]
    })))
    .unwrap()
    .to_json()
    .into_bytes();
    vec![
        ("index.json", index),
        ("index.json.minisig", signature),
        ("packages/solarized.json", solarized),
        ("packages/lumis.json", lumis),
        (
            "keys/keys-1.json",
            keys_json(1, &pair("gen1-main"), &pair("gen1-backup"), &[]),
        ),
        ("keys/keys-2.json", keys_2),
        ("keys/keys-2.json.main.minisig", main),
        ("keys/keys-2.json.backup.minisig", backup),
        (LOCKFILE_NAME, lockfile),
        (AGENTS_FILE_NAME, agents),
    ]
}

/// `index.json` and `index.json.minisig`: index schema 1, minisign's `ED`
/// signature by the main key, the trusted comment
/// `rs-rich-marketplace index serial=N`; and the listings it pins, schema 1
/// (a theme) and schema 2 (a crate), read through it.
#[test]
fn the_index_its_signature_and_its_listings_read_as_written() {
    let signature = text("index.json.minisig");
    assert!(signature.contains(&format!(
        "trusted comment: {INDEX_COMMENT_PREFIX}{SERIAL}\n"
    )));
    let index = verify_index(
        &generation_1(),
        &read("index.json"),
        &signature,
        None,
        now(),
    )
    .expect("the golden index verifies");
    assert_eq!(index.serial(), SERIAL);
    assert_eq!(index.generated(), "2026-10-01T00:00:00Z");
    assert_eq!(index.expires(), "2026-11-01T00:00:00Z");
    assert_eq!(
        index.listings().keys().collect::<Vec<_>>(),
        ["lumis", "solarized"]
    );
    assert_eq!(index.entry("lumis").unwrap().path(), "packages/lumis.json");

    let theme = index
        .read_listing("solarized", &read("packages/solarized.json"))
        .unwrap();
    assert_eq!(theme.schema_version(), 1);
    assert_eq!(theme.kind(), Kind::Theme);
    assert_eq!(theme.tier(), Tier::Community);
    let version = &theme.versions()[0];
    assert_eq!(version.version(), &Version::new(1, 2, 0));
    assert_eq!(version.requires(), &Requires::ThemeFormat(1));
    assert_eq!(version.artifact().size(), THEME.len() as u64);

    let krate = index
        .read_listing("lumis", &read("packages/lumis.json"))
        .unwrap();
    assert_eq!(krate.schema_version(), 2);
    assert_eq!(krate.crate_info().unwrap().name(), "rs-rich-lumis");
    let Requires::PluginApi(requirement) = krate.versions()[0].requires() else {
        panic!("{:?}", krate.versions()[0].requires());
    };
    assert_eq!(requirement.to_string(), "^0.1.0");
    let chosen = resolve(&krate, &host(), &Request::Newest).unwrap();
    assert_eq!(chosen.version(), &Version::new(0, 1, 0));
}

/// `keys/keys-N.json` and a rotation's `.main.minisig`/`.backup.minisig`:
/// keys schema 1, the trusted comment `rs-rich-marketplace keys
/// generation=N`, ids spelt as minisign prints them.
#[test]
fn a_keys_file_and_its_rotation_read_as_written() {
    let root = rich_marketplace::KeySet::from_json(&read("keys/keys-1.json")).unwrap();
    assert_eq!(root, generation_1());
    let main = text("keys/keys-2.json.main.minisig");
    let backup = text("keys/keys-2.json.backup.minisig");
    for signature in [&main, &backup] {
        assert!(signature.contains(&format!("trusted comment: {KEYS_COMMENT_PREFIX}2\n")));
    }
    let keys = read("keys/keys-2.json");
    let (next, kind) = root
        .rotate(Rotation {
            keys_json: &keys,
            main_signature: Some(&main),
            backup_signature: &backup,
        })
        .unwrap();
    assert_eq!(kind, RotationKind::Planned);
    assert_eq!(next.generation(), 2);
    assert_eq!(next.main().id(), pair("gen2-main").trusted.id());
    // The id is the 16 upper-case hex digits minisign prints.
    let id = next.main().id().to_string();
    assert!(text("keys/keys-2.json").contains(&format!("\"id\": \"{id}\"")));
    assert!(
        id.len() == 16
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    );
}

/// `marketplace.lock.json`, lockfile schema 1: read back as written, and
/// written back byte for byte.
#[test]
fn the_lockfile_reads_and_writes_back_byte_for_byte() {
    let golden = text(LOCKFILE_NAME);
    let lock = Lockfile::parse(golden.as_bytes()).unwrap();
    let shout = lock.get("shout").unwrap();
    assert_eq!(shout.kind(), Kind::WasmPlugin);
    assert_eq!(shout.version(), &Version::new(0, 2, 0));
    assert_eq!(shout.tier(), Tier::Community);
    assert_eq!(shout.index_serial(), SERIAL);
    assert_eq!(shout.path(), "shout/shout-0.2.0.wasm");
    assert_eq!(shout.sha256(), sha256(&shout_wasm("0.2.0")));
    assert_eq!(lock.entries().count(), 2);
    assert_eq!(lock.to_json(), golden);
}

/// `agents.json`, agents schema 1: read back as written, and written back
/// byte for byte.
#[test]
fn the_agents_file_reads_and_writes_back_byte_for_byte() {
    let golden = text(AGENTS_FILE_NAME);
    let list = AgentList::parse(golden.as_bytes()).unwrap();
    assert!(list.skipped().is_empty());
    let agent = list.get("echo-agent").unwrap();
    assert_eq!(agent.argv(), ["echo-agent", "--acp"]);
    assert_eq!(agent.env(), ["ECHO_AGENT_API_KEY"]);
    assert_eq!(agent.version(), &Version::new(1, 4, 0));
    assert_eq!(agent.tier(), Tier::Community);
    assert_eq!(list.to_json(), golden);
}

/// What has no version field, and so is frozen for 1.x: a change would
/// refuse every older client.
#[test]
fn the_frozen_strings_are_unchanged() {
    assert_eq!(INDEX_COMMENT_PREFIX, "rs-rich-marketplace index serial=");
    assert_eq!(KEYS_COMMENT_PREFIX, "rs-rich-marketplace keys generation=");
    assert_eq!(rich_marketplace::INDEX_SCHEMA_VERSION, 1);
    assert_eq!(rich_marketplace::KEYS_SCHEMA_VERSION, 1);
    assert_eq!(rich_marketplace::LOCKFILE_SCHEMA_VERSION, 1);
    assert_eq!(rich_marketplace::AGENTS_SCHEMA_VERSION, 1);
    assert_eq!(rich_marketplace::LISTING_SCHEMA_VERSIONS, [1, 2]);
    assert_eq!(LOCKFILE_NAME, "marketplace.lock.json");
    assert_eq!(AGENTS_FILE_NAME, "agents.json");
    assert_eq!(
        rich_marketplace::OFFICIAL_PREFIX,
        "https://github.com/buchochelliq-labs/"
    );
}

#[test]
#[ignore = "writes the golden documents again; only for a deliberate format change"]
fn write_the_golden_documents() {
    for (name, bytes) in documents() {
        let path = golden(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}
