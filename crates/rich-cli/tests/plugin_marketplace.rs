//! `rich plugin`: install, update, remove, enable, disable, verify and
//! publish against a fixture marketplace in a temporary directory, signed
//! with rs-rich-marketplace's test keys. No network: a local marketplace
//! serves artifacts from its `artifacts/HOST/PATH` mirror only.
//!
//! The WASM cases need the `wasm-plugins` feature (a default build has it);
//! the rest run in every build.
//!
//! `write_test_marketplace` (ignored) writes the same marketplace, with the
//! official plugins listed at this workspace's versions, for the CI job that
//! installs from it with the built binary:
//!
//! ```bash
//! RICH_TEST_MARKETPLACE=/tmp/market cargo test -p rs-rich-cli \
//!     --test plugin_marketplace -- --ignored write_test_marketplace
//! ```

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

#[path = "support/official.rs"]
mod official;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn keys_dir() -> PathBuf {
    manifest_dir().join("../rich-marketplace/tests/fixtures/keys")
}

/// A test key pair from rs-rich-marketplace's fixtures.
struct Pair {
    pk: minisign::PublicKey,
    sk: minisign::SecretKey,
    id: String,
    public: String,
}

fn pair(name: &str) -> Pair {
    let public = std::fs::read_to_string(keys_dir().join(format!("{name}.pub"))).unwrap();
    let secret = std::fs::read_to_string(keys_dir().join(format!("{name}.key"))).unwrap();
    let pk = minisign::PublicKeyBox::from_string(&public)
        .and_then(minisign::PublicKey::from_box)
        .unwrap();
    let sk = minisign::SecretKeyBox::from_string(&secret)
        .and_then(minisign::SecretKey::from_unencrypted_box)
        .unwrap();
    // "untrusted comment: minisign public key: ID", then the key.
    let mut lines = public.lines();
    let id = lines
        .next()
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_string();
    let public = lines.next().unwrap().trim().to_string();
    Pair { pk, sk, id, public }
}

impl Pair {
    fn sign(&self, data: &[u8], comment: &str) -> String {
        minisign::sign(
            Some(&self.pk),
            &self.sk,
            Cursor::new(data),
            Some(comment),
            Some("signature from the rs-rich-marketplace test key"),
        )
        .unwrap()
        .to_string()
    }
}

/// `keys-1.json` for the test generation-1 pair.
fn keys_json() -> Vec<u8> {
    let (main, backup) = (pair("gen1-main"), pair("gen1-backup"));
    serde_json::to_vec_pretty(&json!({
        "schema_version": 1,
        "generation": 1,
        "main": {"id": main.id, "public_key": main.public},
        "backup": {"id": backup.id, "public_key": backup.public},
    }))
    .unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

const SHOUT_WAT: &str = include_str!("../../rich-plugin-api/examples/wasm/shout.wat");
const THEME: &[u8] = b"[styles]\nwarning = bold red\ninfo = dim cyan\n";
/// `dusk`, a community theme: `alert` is magenta, `repr.number` underlined.
const DUSK: &[u8] = b"[styles]\nalert = bold magenta\nrepr.number = underline\n";
const BASE: &str = "https://example.test/releases";

/// The shout module with its manifest's version replaced (same length).
fn shout(version: &str) -> Vec<u8> {
    assert_eq!(version.len(), 5);
    wat::parse_str(SHOUT_WAT.replace("version 0.1.0", &format!("version {version}"))).unwrap()
}

/// `team` 1.0.0, a micro pack of one asset, `team/flag` (emoji 🚩), a
/// name no built-in pack has, so `:micro:team/flag:` shows whether the
/// installed pack is loaded.
fn team_pack() -> Vec<u8> {
    use std::io::Write;
    let png = std::fs::read(manifest_dir().join("../rich-micro/builtin/status/success/static.png"))
        .unwrap();
    let pack = json!({
        "schema_version": 1, "name": "team", "version": "1.0.0",
        "description": "The team's flag", "license": "CC0-1.0",
        "author": "The Team", "packages": ["flag"],
    });
    let manifest = json!({
        "schema_version": 1, "name": "team/flag", "alt": "a red flag", "size": "2x1",
        "fallback": {"emoji": "🚩", "text": "F"}, "static": "static.png",
        "version": "1.0.0", "license": "CC0-1.0",
    });
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default());
    for (name, bytes) in [
        ("pack.json", serde_json::to_vec_pretty(&pack).unwrap()),
        (
            "flag/manifest.json",
            serde_json::to_vec_pretty(&manifest).unwrap(),
        ),
        ("flag/static.png", png),
    ] {
        writer.start_file(name, options).unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The fixture marketplace, written to a directory.
struct Market {
    dir: PathBuf,
    /// `packages/ID.json`, as written.
    listings: Vec<(String, Value)>,
    serial: u64,
}

fn version(number: &str, requires: Value, file: &str, body: &[u8], capabilities: Value) -> Value {
    json!({
        "version": number,
        "published": "2026-10-15",
        "requires": requires,
        "artifact": {"url": format!("{BASE}/{file}"), "sha256": sha256(body), "size": body.len()},
        "capabilities": capabilities,
        "permissions": [],
    })
}

fn listing(id: &str, kind: &str, tier: &str, repository: &str, versions: Vec<Value>) -> Value {
    json!({
        "schema_version": 1, "id": id, "kind": kind, "name": id,
        "description": format!("The {id} fixture."), "tier": tier, "license": "MIT",
        "repository": repository, "versions": versions,
    })
}

/// An ACP agent's listing: listed only, its launch command recorded.
fn agent_listing() -> Value {
    let mut value = listing(
        "echo-agent",
        "agent",
        "community",
        "https://github.com/example/echo-agent",
        vec![json!({
            "version": "1.4.0", "published": "2026-10-30",
            "requires": {"acp": 1},
            "artifact": {
                "url": "https://registry.npmjs.org/@example/echo-agent/-/echo-agent-1.4.0.tgz",
                "sha256": "9f2c1e0b6f6d7f0c5a4b3e2d1c0b9a8f7e6d5c4b3a29180716253443526170ab",
                "size": 81920
            },
            "capabilities": [{"kind": "agent", "name": "echo-agent"}],
            "permissions": ["native-code", "network", "process"],
        })],
    );
    value["agent"] = json!({
        "command": "echo-agent",
        "args": ["--acp"],
        "env": ["ECHO_AGENT_API_KEY"],
        "install": "npm install -g @example/echo-agent",
    });
    value
}

/// An official crate's listing as the marketplace has it (its capabilities,
/// permissions and features), at `version`.
fn crate_listing(id: &str, name: &str, version: &str, features: &[&str]) -> Value {
    let (capabilities, permissions) = match id {
        "mermaid" => (
            json!([{"kind": "fence-renderer", "name": "mermaid"}, {"kind": "renderer", "name": "mermaid"}]),
            json!([
                "native-code",
                "filesystem-read",
                "filesystem-write",
                "process"
            ]),
        ),
        "dot" => (
            json!([{"kind": "fence-renderer", "name": "dot"}, {"kind": "fence-renderer", "name": "graphviz"}, {"kind": "renderer", "name": "dot"}]),
            json!(["native-code"]),
        ),
        _ => (
            json!([{"kind": "code-highlighter", "name": id}]),
            json!(["native-code"]),
        ),
    };
    let mut value = listing(
        id,
        "crate",
        "official",
        "https://github.com/buchochelliq-labs/rs-rich-cli",
        vec![json!({
            "version": version, "published": "2026-10-20",
            "requires": {"plugin_api": rich_ext::plugin::PLUGIN_API_VERSION},
            "artifact": {
                "url": format!("https://static.crates.io/crates/{name}/{name}-{version}.crate"),
                "sha256": "6ca5b3f974d2ead0191b462b81164c750a3e03c6629f9a5783fb819d43a0e9ac",
                "size": 98304
            },
            "capabilities": capabilities,
            "permissions": permissions,
        })],
    );
    value["crate"] = json!({"name": name, "features": features});
    value
}

/// The official artifacts (tests/support/official.rs), served from the
/// marketplace's own `artifacts/` as the real one serves them, and their
/// listings as the marketplace repository has them: `textcase` and the
/// built-in micro packs.
fn official_listings(dir: &Path) -> Vec<(String, Value)> {
    let mirror = dir.join(
        "artifacts/raw.githubusercontent.com/buchochelliq-labs/rs-rich-marketplace/main/artifacts",
    );
    let official_version = |path: &str, body: &[u8], number: &str, requires: Value| {
        let file = mirror.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, body).unwrap();
        json!({
            "version": number, "published": "2026-10-26", "requires": requires,
            "artifact": {"url": official::url(path), "sha256": sha256(body), "size": body.len()},
        })
    };
    let repository = "https://github.com/buchochelliq-labs/rs-rich-cli";
    let mut out = Vec::new();
    for (path, body) in official::artifacts() {
        let id = path.split('/').next().unwrap().to_string();
        let value = if id == official::TEXTCASE.0 {
            let mut v = official_version(&path, &body, official::TEXTCASE.1, json!({"abi": "1.0"}));
            v["source_revision"] = json!(official::TEXTCASE_SOURCE_REVISION);
            v["capabilities"] = json!([
                {"kind": "transform", "name": "upcase"},
                {"kind": "transform", "name": "downcase"},
                {"kind": "fence-ansi", "name": "loud"},
            ]);
            v["permissions"] = json!(["ansi-output"]);
            listing(&id, "wasm-plugin", "official", repository, vec![v])
        } else {
            let (_, number) = official::PACKS.iter().find(|(n, _)| *n == id).unwrap();
            let pack: Value = serde_json::from_slice(
                &std::fs::read(
                    manifest_dir()
                        .join("../rich-micro/builtin")
                        .join(&id)
                        .join("pack.json"),
                )
                .unwrap(),
            )
            .unwrap();
            let mut v = official_version(&path, &body, number, json!({"micro_schema": 1}));
            v["capabilities"] = json!(pack["packages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| json!({"kind": "asset", "name": format!("{id}/{}", p.as_str().unwrap())}))
                .collect::<Vec<_>>());
            v["permissions"] = json!([]);
            listing(&id, "micro-pack", "official", repository, vec![v])
        };
        out.push((id, value));
    }
    out
}

/// A workspace crate's version, from its manifest.
fn workspace_version(dir: &str) -> String {
    let text =
        std::fs::read_to_string(manifest_dir().join("..").join(dir).join("Cargo.toml")).unwrap();
    let manifest: toml::Value = toml::from_str(&text).unwrap();
    manifest["package"]["version"].as_str().unwrap().to_string()
}

impl Market {
    /// `shout` (0.1.0 good, 0.0.9 yanked), `future` (a WASM plugin for ABI
    /// 2 only), `solarized` (a theme), `broken` (a theme whose file does not
    /// match its hash), `dusk` (a community theme), the official crates,
    /// listed only, and the official `textcase` plugin and micro packs, as
    /// the marketplace lists them.
    fn write(dir: &Path) -> Market {
        let artifacts = dir.join("artifacts/example.test/releases");
        std::fs::create_dir_all(&artifacts).unwrap();
        let put = |file: &str, body: &[u8]| std::fs::write(artifacts.join(file), body).unwrap();
        let caps = json!([{"kind": "transform", "name": "upper"}, {"kind": "fence-markup", "name": "shout"}]);
        let wasm = |number: &str| {
            let body = shout(number);
            put(&format!("shout-{number}.wasm"), &body);
            let mut v = version(
                number,
                json!({"abi": "1.0"}),
                &format!("shout-{number}.wasm"),
                &body,
                caps.clone(),
            );
            v["source_revision"] = json!("e26c737c5e9741d94abfea61e9d2065c6b59f2e5");
            v
        };
        let mut old = wasm("0.0.9");
        old["yanked"] = json!(true);
        old["yank_reason"] = json!("Drops combining marks; use 0.1.0.");
        let shout_listing = listing(
            "shout",
            "wasm-plugin",
            "community",
            "https://github.com/example/rich-shout",
            vec![wasm("0.1.0"), old],
        );

        let future_body = shout("0.1.0");
        put("future-3.0.0.wasm", &future_body);
        let mut future = version(
            "3.0.0",
            json!({"abi": "2.0"}),
            "future-3.0.0.wasm",
            &future_body,
            caps.clone(),
        );
        future["source_revision"] = json!("e26c737c5e9741d94abfea61e9d2065c6b59f2e5");
        let future = listing(
            "future",
            "wasm-plugin",
            "community",
            "https://github.com/example/rich-future",
            vec![future],
        );

        put("solarized.ini", THEME);
        let theme_caps = |id: &str| json!([{"kind": "theme", "name": id}]);
        let solarized = listing(
            "solarized",
            "theme",
            "reviewed",
            "https://github.com/example/rich-solarized",
            vec![version(
                "1.2.0",
                json!({"theme_format": 1}),
                "solarized.ini",
                THEME,
                theme_caps("solarized"),
            )],
        );
        // Listed with the hash of THEME, but the file served differs.
        let other = b"[styles]\nwarning = dim  red\ninfo = dim cyan\n";
        assert_eq!(other.len(), THEME.len());
        put("broken.ini", other);
        let broken = listing(
            "broken",
            "theme",
            "community",
            "https://github.com/example/rich-broken",
            vec![version(
                "1.0.0",
                json!({"theme_format": 1}),
                "broken.ini",
                THEME,
                theme_caps("broken"),
            )],
        );

        put("dusk-0.3.0.ini", DUSK);
        let dusk = listing(
            "dusk",
            "theme",
            "community",
            "https://github.com/example/rich-dusk",
            vec![version(
                "0.3.0",
                json!({"theme_format": 1}),
                "dusk-0.3.0.ini",
                DUSK,
                theme_caps("dusk"),
            )],
        );

        let team = team_pack();
        put("team-1.0.0.richmicro", &team);
        let team = listing(
            "team",
            "micro-pack",
            "community",
            "https://github.com/example/team-icons",
            vec![version(
                "1.0.0",
                json!({"micro_schema": 1}),
                "team-1.0.0.richmicro",
                &team,
                json!([{"kind": "asset", "name": "team/flag"}]),
            )],
        );

        let listings = vec![
            ("team".to_string(), team),
            ("shout".to_string(), shout_listing),
            ("future".to_string(), future),
            ("solarized".to_string(), solarized),
            ("broken".to_string(), broken),
            ("dusk".to_string(), dusk),
            (
                "mermaid".to_string(),
                crate_listing(
                    "mermaid",
                    "rs-rich-mermaid",
                    &workspace_version("rich-mermaid"),
                    &[],
                ),
            ),
            (
                "dot".to_string(),
                crate_listing(
                    "dot",
                    "rs-rich-diagram",
                    &workspace_version("rich-diagram"),
                    &["plugin"],
                ),
            ),
            (
                "lumis".to_string(),
                crate_listing(
                    "lumis",
                    "rs-rich-lumis",
                    &workspace_version("rich-lumis"),
                    &[],
                ),
            ),
        ];
        let mut listings = listings;
        listings.push(("echo-agent".to_string(), agent_listing()));
        listings.extend(official_listings(dir));
        std::fs::create_dir_all(dir.join("keys")).unwrap();
        std::fs::write(dir.join("keys/keys-1.json"), keys_json()).unwrap();
        let mut market = Market {
            dir: dir.to_path_buf(),
            listings,
            serial: 0,
        };
        market.publish(1);
        market
    }

    /// Write every listing and a fresh index at `serial`, signed by the
    /// test main key.
    fn publish(&mut self, serial: u64) {
        let packages = self.dir.join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        let mut entries = serde_json::Map::new();
        for (id, value) in &self.listings {
            let bytes = serde_json::to_vec_pretty(value).unwrap();
            std::fs::write(packages.join(format!("{id}.json")), &bytes).unwrap();
            entries.insert(
                id.clone(),
                json!({"path": format!("packages/{id}.json"), "sha256": sha256(&bytes)}),
            );
        }
        let index = serde_json::to_vec_pretty(&json!({
            "schema_version": 1,
            "serial": serial,
            "generated": "2026-10-01T00:00:00Z",
            "expires": "2099-01-01T00:00:00Z",
            "listings": entries,
        }))
        .unwrap();
        let signature = pair("gen1-main").sign(
            &index,
            &format!("rs-rich-marketplace index serial={serial}"),
        );
        std::fs::write(self.dir.join("index.json"), &index).unwrap();
        std::fs::write(self.dir.join("index.json.minisig"), signature).unwrap();
        self.serial = serial;
    }

    fn listing_mut(&mut self, id: &str) -> &mut Value {
        &mut self.listings.iter_mut().find(|(i, _)| i == id).unwrap().1
    }
}

/// A fixture marketplace, a home and an install directory.
struct World {
    _root: tempfile::TempDir,
    root: PathBuf,
    market: Market,
    plugins: PathBuf,
    home: PathBuf,
}

fn world() -> World {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().to_path_buf();
    let market = Market::write(&path.join("market"));
    let home = path.join("home");
    std::fs::create_dir_all(&home).unwrap();
    World {
        _root: root,
        plugins: path.join("plugins"),
        market,
        home,
        root: path,
    }
}

impl World {
    fn keys(&self) -> PathBuf {
        self.market.dir.join("keys/keys-1.json")
    }

    /// `rich plugin ARGS` against the fixture.
    fn plugin(&self, args: &[&str]) -> Output {
        let market = self.market.dir.to_str().unwrap().to_string();
        let keys = self.keys().to_str().unwrap().to_string();
        let mut all = vec!["plugin"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--marketplace", &market, "--marketplace-keys", &keys]);
        self.rich(&all)
    }

    /// `rich ARGS`, with the install directory in RICH_PLUGIN_DIR.
    fn rich(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// The command [`World::rich`] runs.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rich"));
        command
            .current_dir(&self.root)
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("RICH_PLUGIN_DIR", &self.plugins)
            .env_remove("RICH_MARKETPLACE")
            .env_remove("RICH_MARKETPLACE_KEYS")
            .env("COLUMNS", "120")
            .env("NO_COLOR", "1")
            .args(args)
            .stdin(Stdio::null());
        command
    }

    fn lockfile(&self) -> Value {
        match std::fs::read(self.plugins.join("marketplace.lock.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap(),
            Err(_) => json!({"packages": {}}),
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[track_caller]
fn assert_code(out: &Output, code: i32) {
    assert_eq!(
        out.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

#[test]
fn search_and_info_show_tier_versions_and_the_crate_line() {
    let w = world();
    let out = w.plugin(&["search"]);
    assert_code(&out, 0);
    let stdout = text(&out.stdout);
    for id in ["shout", "solarized", "mermaid", "dot", "lumis"] {
        assert!(stdout.contains(id), "{id}: {stdout}");
    }
    let out = w.plugin(&["search", "SOLAR"]);
    assert!(text(&out.stdout).contains("solarized"));
    assert!(!text(&out.stdout).contains("shout"));

    let out = w.plugin(&["info", "shout"]);
    assert_code(&out, 0);
    let stdout = text(&out.stdout);
    for expected in [
        "community",
        "0.1.0",
        "0.0.9",
        "Drops combining marks",
        "fence-markup shout",
    ] {
        assert!(stdout.contains(expected), "{expected}: {stdout}");
    }
    let out = w.plugin(&["info", "dot", "--report", "json"]);
    assert_code(&out, 0);
    assert!(out.stdout.is_empty());
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["result"]["kind"], "crate");
    assert_eq!(report["result"]["crate"]["features"][0], "plugin");
    assert_eq!(report["result"]["versions"][0]["compatible"], true);

    let out = w.plugin(&["info", "nope"]);
    assert_code(&out, 2);
}

#[test]
fn a_crate_is_refused_with_its_cargo_add_line() {
    let w = world();
    let out = w.plugin(&["install", "mermaid", "--yes"]);
    assert_code(&out, 2);
    let version = workspace_version("rich-mermaid");
    assert!(
        text(&out.stderr).contains(&format!("cargo add rs-rich-mermaid@={version}")),
        "{}",
        text(&out.stderr)
    );
    assert!(!w.plugins.join("marketplace.lock.json").exists());
}

#[test]
fn an_agent_is_found_by_kind_and_recorded_never_installed() {
    let w = world();
    let out = w.plugin(&["search", "--kind", "agent"]);
    assert_code(&out, 0);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("echo-agent"), "{stdout}");
    assert!(!stdout.contains("solarized"), "{stdout}");
    // Recorded with no confirmation, as nothing is downloaded or run, but
    // said first: whose it is, its tier and the command Cornacai would run.
    let out = w.plugin(&["install", "echo-agent"]);
    assert_code(&out, 0);
    let stderr = text(&out.stderr);
    for said in [
        "community: ",
        "https://github.com/example/echo-agent",
        "Agent Client Protocol 1",
        "native-code",
        "echo-agent --acp",
    ] {
        assert!(stderr.contains(said), "{said}: {stderr}");
    }
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("Recorded agent echo-agent 1.4.0"),
        "{stdout}"
    );
    assert!(stdout.contains("`echo-agent --acp`"), "{stdout}");
    assert!(
        stdout.contains("npm install -g @example/echo-agent"),
        "{stdout}"
    );
    assert!(stdout.contains("ECHO_AGENT_API_KEY"), "{stdout}");
    assert!(!w.plugins.join("marketplace.lock.json").exists());
    let agents: Value =
        serde_json::from_slice(&std::fs::read(w.plugins.join("agents.json")).unwrap()).unwrap();
    assert_eq!(agents["agents"][0]["command"], "echo-agent");
    assert_eq!(agents["agents"][0]["args"][0], "--acp");
    let out = w.plugin(&["list"]);
    assert_code(&out, 0);
    assert!(
        text(&out.stdout).contains("echo-agent --acp"),
        "{}",
        text(&out.stdout)
    );
    let out = w.plugin(&["remove", "echo-agent"]);
    assert_code(&out, 0);
    assert!(text(&out.stdout).contains("Forgot agent echo-agent"));
    let agents: Value =
        serde_json::from_slice(&std::fs::read(w.plugins.join("agents.json")).unwrap()).unwrap();
    assert_eq!(agents["agents"], json!([]));
    assert_code(&w.plugin(&["remove", "echo-agent"]), 2);
}

/// A kind this release does not know (a newer release's) is left out of
/// a search with a warning, not fatal to it.
#[test]
fn a_listing_of_an_unknown_kind_does_not_stop_a_search() {
    let mut w = world();
    let mut future = agent_listing();
    future["id"] = json!("hologram");
    future["kind"] = json!("hologram-pack");
    w.market.listings.push(("hologram".to_string(), future));
    let serial = w.market.serial + 1;
    w.market.publish(serial);
    let out = w.plugin(&["search"]);
    assert_code(&out, 0);
    assert!(
        text(&out.stdout).contains("solarized"),
        "{}",
        text(&out.stdout)
    );
    assert!(!text(&out.stdout).contains("hologram"));
    assert!(
        text(&out.stderr).contains("left out 1 listing(s)")
            && text(&out.stderr).contains("hologram"),
        "{}",
        text(&out.stderr)
    );
    // Asked for by name, it is still refused, saying why.
    let out = w.plugin(&["info", "hologram"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("update rs-rich"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn install_list_disable_enable_and_remove_a_theme() {
    let w = world();
    // Without a terminal and without --yes, nothing is asked or written.
    let out = w.plugin(&["install", "solarized"]);
    assert_code(&out, 3);
    assert!(text(&out.stderr).contains("--yes"), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("reviewed"),
        "the summary: {}",
        text(&out.stderr)
    );
    assert!(!w.plugins.join("marketplace.lock.json").exists());

    let out = w.plugin(&["install", "solarized", "--yes"]);
    assert_code(&out, 0);
    assert!(text(&out.stdout).contains("Installed solarized 1.2.0"));
    let lock = w.lockfile();
    let entry = &lock["packages"]["solarized"];
    assert_eq!(entry["version"], "1.2.0");
    assert_eq!(entry["sha256"], sha256(THEME));
    assert_eq!(entry["index_serial"], 1);
    assert_eq!(
        std::fs::read(w.plugins.join("solarized/solarized-1.2.0.ini")).unwrap(),
        THEME
    );
    // A second install is a no-op.
    let out = w.plugin(&["install", "solarized", "--yes"]);
    assert_code(&out, 0);
    assert!(text(&out.stdout).contains("already installed"));

    let out = w.plugin(&["list"]);
    assert_code(&out, 0);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("solarized") && stdout.contains("yes") && stdout.contains("ok"));

    assert_code(&w.plugin(&["disable", "solarized"]), 0);
    let out = w.plugin(&["list", "--report", "json"]);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["result"]["packages"][0]["enabled"], false);
    assert_code(&w.plugin(&["enable", "solarized"]), 0);
    let out = w.plugin(&["list", "--report", "json"]);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["result"]["packages"][0]["enabled"], true);
    assert_code(&w.plugin(&["disable", "shout"]), 2);

    let out = w.plugin(&["remove", "solarized"]);
    assert_code(&out, 0);
    assert!(w.lockfile()["packages"].as_object().unwrap().is_empty());
    assert!(!w.plugins.join("solarized").exists());
    assert_code(&w.plugin(&["remove", "solarized"]), 2);
}

#[test]
fn a_newer_state_schema_is_refused_before_anything_changes() {
    let w = world();
    assert_code(&w.plugin(&["install", "solarized", "--yes"]), 0);
    let state = w.plugins.join("marketplace.state.json");
    std::fs::write(&state, r#"{"schema_version": 2, "elsewhere": true}"#).unwrap();
    let lock = std::fs::read(w.plugins.join("marketplace.lock.json")).unwrap();
    let artifact = w.plugins.join("solarized/solarized-1.2.0.ini");
    for args in [
        &["remove", "solarized"][..],
        &["disable", "solarized"],
        &["install", "echo-agent", "--yes"],
        &["update", "--yes"],
    ] {
        let out = w.plugin(args);
        assert_code(&out, 3);
        assert!(
            text(&out.stderr).contains("needs a newer rich"),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert_eq!(
            std::fs::read(w.plugins.join("marketplace.lock.json")).unwrap(),
            lock,
            "{args:?}"
        );
        assert_eq!(std::fs::read(&artifact).unwrap(), THEME, "{args:?}");
        assert!(
            std::fs::read_to_string(&state)
                .unwrap()
                .contains("elsewhere")
        );
    }
    // Reading still works.
    assert_code(&w.plugin(&["list"]), 0);
}

#[test]
fn a_bad_hash_is_refused_and_nothing_is_written() {
    let w = world();
    let out = w.plugin(&["install", "broken", "--yes", "--report", "json"]);
    assert_code(&out, 4);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["code"], "data");
    assert!(
        report["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SHA-256"),
        "{report}"
    );
    assert!(!w.plugins.join("broken").exists());
    assert!(!w.plugins.join("marketplace.lock.json").exists());
}

#[test]
fn a_yanked_version_and_an_abi_this_host_cannot_load_are_refused() {
    let w = world();
    let out = w.plugin(&["install", "shout@0.0.9", "--yes"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("yanked: Drops combining marks"),
        "{}",
        text(&out.stderr)
    );
    let out = w.plugin(&["install", "future", "--yes"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("need a newer rs-rich"),
        "{}",
        text(&out.stderr)
    );
    let out = w.plugin(&["install", "shout@9.9.9", "--yes"]);
    assert_code(&out, 2);
    assert!(!w.plugins.join("marketplace.lock.json").exists());
}

/// `--marketplace LOCATION` with its own index, under the fixture's keys.
fn plugin_at(w: &World, location: &Path, args: &[&str]) -> Output {
    let keys = w.keys().to_str().unwrap().to_string();
    let mut all = vec!["plugin"];
    all.extend_from_slice(args);
    all.extend_from_slice(&[
        "--marketplace",
        location.to_str().unwrap(),
        "--marketplace-keys",
        &keys,
    ]);
    w.rich(&all)
}

/// A second location serving the same marketplace (a mirror), at `serial`.
fn mirror(w: &World, serial: u64) -> PathBuf {
    let mut copy = Market {
        dir: w.root.join(format!("mirror-{serial}")),
        listings: w.market.listings.clone(),
        serial: 0,
    };
    std::fs::create_dir_all(copy.dir.join("keys")).unwrap();
    std::fs::copy(w.keys(), copy.dir.join("keys/keys-1.json")).unwrap();
    copy.publish(serial);
    copy.dir
}

#[test]
fn rollback_memory_is_kept_per_trust_root() {
    let mut w = world();
    w.market.publish(5);
    assert_code(&w.plugin(&["search"]), 0);
    // Another location under the same keys cannot serve an older index.
    let older = mirror(&w, 4);
    let out = plugin_at(&w, &older, &["search"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("rollback"),
        "{}",
        text(&out.stderr)
    );
    // A newer one is accepted, and then the first location's serial 5 is
    // the older one.
    let newer = mirror(&w, 6);
    assert_code(&plugin_at(&w, &newer, &["search"]), 0);
    let out = w.plugin(&["search"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("rollback"),
        "{}",
        text(&out.stderr)
    );
    // The report says why within the data class (#964 item 5b).
    let out = w.plugin(&["search", "--report", "json"]);
    assert_code(&out, 4);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["code"], "data", "{report}");
    assert_eq!(report["error"]["kind"], "rollback", "{report}");
    assert_eq!(report["command"], "plugin search", "{report}");
    let state: Value =
        serde_json::from_slice(&std::fs::read(w.plugins.join("marketplace.state.json")).unwrap())
            .unwrap();
    let root = pair("gen1-main").id.clone();
    assert_eq!(state["accepted"][&root]["serial"], 6, "{state}");
}

#[test]
fn rollback_memory_kept_per_location_moves_to_its_root() {
    // A state file as releases before 0.1.0 wrote it: the last index per
    // location. It still refuses a rollback there, and moves to the root.
    let mut w = world();
    w.market.publish(5);
    assert_code(&w.plugin(&["search"]), 0);
    let path = w.plugins.join("marketplace.state.json");
    let mut state: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let root = pair("gen1-main").id.clone();
    let accepted = state["accepted"][&root].clone();
    assert_eq!(accepted["serial"], 5);
    let location = std::fs::canonicalize(&w.market.dir).unwrap_or_else(|_| w.market.dir.clone());
    let key = format!("file://{}", location.display());
    state["accepted"] = json!({});
    state["marketplaces"] = json!({ key: accepted });
    std::fs::write(&path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    let legacy = text(&std::fs::read(&path).unwrap());

    w.market.publish(4);
    let out = w.plugin(&["search"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("rollback"),
        "{}",
        text(&out.stderr)
    );
    // The refusal changed nothing.
    assert_eq!(text(&std::fs::read(&path).unwrap()), legacy);
    // Accepted, the location's memory becomes the root's: a mirror under
    // the same keys is held to it.
    w.market.publish(5);
    assert_code(&w.plugin(&["search"]), 0);
    let state: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(state["accepted"][&root]["serial"], 5, "{state}");
    assert_eq!(state["marketplaces"], json!({}), "{state}");
    let older = mirror(&w, 4);
    assert_code(&plugin_at(&w, &older, &["search"]), 4);
}

#[test]
fn a_trust_root_that_is_not_the_official_one_is_said() {
    let w = world();
    // The fixture's own keys: said on standard error, once.
    let out = w.plugin(&["search"]);
    assert_code(&out, 0);
    let note = format!(
        "rich: note: trusting the marketplace keys in {} (from --marketplace-keys; main key {}), \
         not the official keys built into rich\n",
        w.keys().display(),
        pair("gen1-main").id
    );
    assert_eq!(
        text(&out.stderr).matches(&note).count(),
        1,
        "{}",
        text(&out.stderr)
    );
    // The same from the environment, named as such.
    let out = w
        .command(&[
            "plugin",
            "search",
            "--marketplace",
            w.market.dir.to_str().unwrap(),
        ])
        .env("RICH_MARKETPLACE_KEYS", w.keys())
        .output()
        .unwrap();
    assert_code(&out, 0);
    assert!(
        text(&out.stderr).contains("(from RICH_MARKETPLACE_KEYS; main key"),
        "{}",
        text(&out.stderr)
    );
    // With a JSON report, standard error stays one document: the note is in
    // its `notices`, on success and on failure.
    let out = w.plugin(&["info", "dot", "--report", "json"]);
    assert_code(&out, 0);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert!(
        report["notices"][0]["message"]
            .as_str()
            .unwrap()
            .starts_with("trusting the marketplace keys in")
            && report["notices"][0]["level"] == "note",
        "{report}"
    );
    let out = w.plugin(&["info", "nothing-here", "--report", "json"]);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(
        report["notices"].as_array().map(Vec::len),
        Some(1),
        "{report}"
    );
    // `rich doctor` says which root `rich plugin` would use.
    let out = w
        .command(&["doctor"])
        .env("RICH_MARKETPLACE_KEYS", w.keys())
        .output()
        .unwrap();
    assert_code(&out, 0);
    let line = format!(
        "Marketplace trust root: {} from RICH_MARKETPLACE_KEYS (main key {}), not the official keys",
        w.keys().display(),
        pair("gen1-main").id
    );
    assert!(text(&out.stdout).contains(&line), "{}", text(&out.stdout));
    let out = w
        .command(&["doctor", "--report", "json"])
        .env("RICH_MARKETPLACE_KEYS", w.keys())
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout)
        .or_else(|_| serde_json::from_slice(&out.stderr))
        .unwrap();
    let root = if report["marketplace"].is_null() {
        &report["result"]["marketplace"]
    } else {
        &report["marketplace"]
    };
    assert_eq!(
        root["trust_root"]["source"], "RICH_MARKETPLACE_KEYS",
        "{report}"
    );
    assert_eq!(root["trust_root"]["official"], false);
    let out = w.command(&["doctor"]).output().unwrap();
    assert!(
        text(&out.stdout).contains("Marketplace trust root: the official keys (main key "),
        "{}",
        text(&out.stdout)
    );
}

const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_decode(text: &str) -> Vec<u8> {
    let value = |c: u8| BASE64.iter().position(|&b| b == c).unwrap() as u32;
    let bytes: Vec<u8> = text.trim().bytes().filter(|&b| b != b'=').collect();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &c)| n | value(c) << (18 - 6 * i));
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The official trust root compiled into rich, as a `keys-1.json` value.
fn official_keys() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rich-marketplace/keys/keys-1.json"
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// A keys file is the official root only when all its keys are the
/// official ones, the public keys themselves and not only their ids: one
/// that keeps the official main key's id but differs anywhere else is said
/// as a root of its own, by `rich plugin` and by `rich doctor`.
#[test]
fn a_trust_root_is_official_only_with_every_official_key() {
    let w = world();
    let official = official_keys();
    // The official keys themselves: nothing said.
    let same = w.root.join("same-keys.json");
    std::fs::write(&same, serde_json::to_vec_pretty(&official).unwrap()).unwrap();
    // The official main key, with another backup key.
    let mut other_backup = official.clone();
    other_backup["backup"] =
        json!({"id": pair("gen1-backup").id, "public_key": pair("gen1-backup").public});
    let other_backup_path = w.root.join("other-backup.json");
    std::fs::write(
        &other_backup_path,
        serde_json::to_vec_pretty(&other_backup).unwrap(),
    )
    .unwrap();
    // The official main key's id over other key bytes (a test key's, its
    // id bytes set to the official one's).
    let mut raw = base64_decode(&pair("gen1-main").public);
    let official_raw = base64_decode(official["main"]["public_key"].as_str().unwrap());
    raw[2..10].copy_from_slice(&official_raw[2..10]);
    assert_ne!(raw, official_raw);
    let mut same_id = official.clone();
    same_id["main"]["public_key"] = json!(base64_encode(&raw));
    let same_id_path = w.root.join("same-id.json");
    std::fs::write(&same_id_path, serde_json::to_vec_pretty(&same_id).unwrap()).unwrap();

    let market = w.market.dir.to_str().unwrap().to_string();
    let run = |keys: &Path| {
        w.rich(&[
            "plugin",
            "search",
            "--marketplace",
            &market,
            "--marketplace-keys",
            keys.to_str().unwrap(),
        ])
    };
    let note = "rich: note: trusting the marketplace keys in ";
    assert!(
        !text(&run(&same).stderr).contains(note),
        "{}",
        text(&run(&same).stderr)
    );
    for path in [&other_backup_path, &same_id_path] {
        let out = run(path);
        assert!(
            text(&out.stderr).contains(note),
            "{}: {}",
            path.display(),
            text(&out.stderr)
        );
        let out = w
            .command(&["doctor", "--report", "json"])
            .env("RICH_MARKETPLACE_KEYS", path)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            report["marketplace"]["trust_root"]["official"],
            false,
            "{}",
            path.display()
        );
        let out = w
            .command(&["doctor"])
            .env("RICH_MARKETPLACE_KEYS", path)
            .output()
            .unwrap();
        assert!(
            text(&out.stdout).contains("not the official keys"),
            "{}",
            text(&out.stdout)
        );
    }
    let out = w
        .command(&["doctor", "--report", "json"])
        .env("RICH_MARKETPLACE_KEYS", &same)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["marketplace"]["trust_root"]["official"], true);
}

/// With `--report json`, a warning about what was left out (an
/// `agents.json` entry, a lockfile entry of an unknown kind) is in the
/// report's `notices`, so standard error stays one JSON document.
#[test]
fn warnings_go_in_the_json_report() {
    let w = world();
    std::fs::create_dir_all(&w.plugins).unwrap();
    let broken = r#"{"schema_version": 1, "agents": [
        {"id": "other", "name": "Other", "tier": "community", "version": "1.0.0",
         "command": "/tmp/other"}]}"#;
    let agents_warning = |out: &Output| {
        assert_code(out, 0);
        let report: Value = serde_json::from_slice(&out.stderr)
            .unwrap_or_else(|e| panic!("{e}: {}", text(&out.stderr)));
        let notices = report["notices"].to_string();
        assert!(
            notices.contains("left out 1 agent(s)") && notices.contains("other"),
            "{report}"
        );
    };
    // Recording an agent.
    std::fs::write(w.plugins.join("agents.json"), broken).unwrap();
    agents_warning(&w.plugin(&["install", "echo-agent", "--report", "json"]));
    // Removing one.
    std::fs::write(w.plugins.join("agents.json"), broken).unwrap();
    let out = w.plugin(&["install", "echo-agent"]);
    assert_code(&out, 0);
    assert!(
        text(&out.stderr).contains("rich: warning: "),
        "{}",
        text(&out.stderr)
    );
    std::fs::write(
        w.plugins.join("agents.json"),
        broken.replace(
            "]}",
            r#", {"id": "echo-agent", "name": "Echo", "tier": "community",
            "version": "1.4.0", "command": "echo-agent"}]}"#,
        ),
    )
    .unwrap();
    agents_warning(&w.plugin(&["remove", "echo-agent", "--report", "json"]));
    // A lockfile entry of a kind this rich does not know.
    let sha = "0".repeat(64);
    std::fs::write(
        w.plugins.join("marketplace.lock.json"),
        json!({"schema_version": 1, "packages": {"glyphs": {
            "kind": "font", "version": "1.0.0", "tier": "community",
            "url": "https://example.test/glyphs.ttf", "sha256": sha, "size": 1,
            "index_serial": 1, "path": "glyphs/glyphs-1.0.0.ttf"}}})
        .to_string(),
    )
    .unwrap();
    let out = w.plugin(&["list", "--report", "json"]);
    assert_code(&out, 0);
    let report: Value = serde_json::from_slice(&out.stderr)
        .unwrap_or_else(|e| panic!("{e}: {}", text(&out.stderr)));
    assert!(report["notices"].to_string().contains("glyphs"), "{report}");
}

#[test]
fn a_bad_signature_and_a_rollback_are_refused() {
    let mut w = world();
    w.market.publish(5);
    assert_code(&w.plugin(&["search"]), 0);
    // An older index, validly signed, after serial 5 was seen.
    w.market.publish(4);
    let out = w.plugin(&["search"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("rollback"),
        "{}",
        text(&out.stderr)
    );
    // A signature by another key.
    let index = std::fs::read(w.market.dir.join("index.json")).unwrap();
    let forged = pair("stranger").sign(&index, "rs-rich-marketplace index serial=4");
    std::fs::write(w.market.dir.join("index.json.minisig"), forged).unwrap();
    let out = w.plugin(&["search"]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("signed by key"),
        "{}",
        text(&out.stderr)
    );
    // No keys named: the official ones are trusted, and this test
    // marketplace's own key is not one of them.
    let out = w.rich(&[
        "plugin",
        "search",
        "--marketplace",
        w.market.dir.to_str().unwrap(),
    ]);
    assert_code(&out, 4);
    assert!(
        text(&out.stderr).contains("signed by key"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn verify_reports_a_changed_file_and_a_version_yanked_since() {
    let mut w = world();
    assert_code(&w.plugin(&["install", "solarized", "--yes"]), 0);
    let out = w.plugin(&["verify"]);
    assert_code(&out, 0);
    assert!(text(&out.stdout).contains("Checked 1 installed package against index serial 1"));

    // Yanked since: reported with its reason, still exit 0, and `list`
    // shows it with no network.
    let solarized = w.market.listing_mut("solarized");
    solarized["versions"][0]["yanked"] = json!(true);
    solarized["versions"][0]["yank_reason"] = json!("Wrong colours; use 1.2.1.");
    w.market.publish(2);
    let out = w.plugin(&["verify", "--report", "json"]);
    assert_code(&out, 0);
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(
        report["result"]["yanked"][0]["reason"],
        "Wrong colours; use 1.2.1."
    );
    assert_eq!(report["result"]["index_serial"], 2);
    let out = w.plugin(&["list"]);
    assert!(
        text(&out.stdout).contains("Wrong colours"),
        "{}",
        text(&out.stdout)
    );

    // A file changed on disk.
    std::fs::write(
        w.plugins.join("solarized/solarized-1.2.0.ini"),
        b"[styles]\n",
    )
    .unwrap();
    // A check that found a mismatch: the gate class, 5 (#964 item 5a).
    let out = w.plugin(&["verify"]);
    assert_code(&out, 5);
    assert!(
        text(&out.stdout).contains("solarized"),
        "{}",
        text(&out.stdout)
    );
    let out = w.plugin(&["list"]);
    assert!(text(&out.stdout).contains("changed"));
}

#[test]
fn update_moves_off_a_yanked_version() {
    let mut w = world();
    assert_code(&w.plugin(&["install", "solarized", "--yes"]), 0);
    let out = w.plugin(&["update", "--yes"]);
    assert_code(&out, 0);
    assert!(text(&out.stdout).contains("up to date"));

    let newer = b"[styles]\nwarning = bold red\ninfo = cyan\n".to_vec();
    std::fs::write(
        w.market
            .dir
            .join("artifacts/example.test/releases/solarized-1.3.0.ini"),
        &newer,
    )
    .unwrap();
    let added = version(
        "1.3.0",
        json!({"theme_format": 1}),
        "solarized-1.3.0.ini",
        &newer,
        json!([{"kind": "theme", "name": "solarized"}]),
    );
    let listing = w.market.listing_mut("solarized");
    listing["versions"].as_array_mut().unwrap().insert(0, added);
    w.market.publish(2);
    // Declined without a terminal: exit 3, and nothing changes.
    assert_code(&w.plugin(&["update"]), 3);
    assert_eq!(w.lockfile()["packages"]["solarized"]["version"], "1.2.0");
    let out = w.plugin(&["update", "--yes"]);
    assert_code(&out, 0);
    assert!(
        text(&out.stdout).contains("1.2.0 -> 1.3.0"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(w.lockfile()["packages"]["solarized"]["version"], "1.3.0");
    assert!(!w.plugins.join("solarized/solarized-1.2.0.ini").exists());
}

#[test]
fn publish_writes_a_listing_the_marketplace_accepts() {
    let w = world();
    let theme = w.root.join("nord.ini");
    std::fs::write(&theme, THEME).unwrap();
    let output = w.root.join("out/nord.json");
    let out = w.rich(&[
        "plugin",
        "publish",
        theme.to_str().unwrap(),
        "--url",
        "https://example.test/releases/nord.ini",
        "--version",
        "1.0.0",
        "--license",
        "MIT",
        "--repository",
        "https://github.com/example/nord",
        "--description",
        "Nord colours.",
        "--published",
        "2026-10-25",
        "--output",
        output.to_str().unwrap(),
    ]);
    assert_code(&out, 0);
    let listing: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(listing["id"], "nord");
    assert_eq!(listing["kind"], "theme");
    assert_eq!(listing["tier"], "community");
    let version = &listing["versions"][0];
    assert_eq!(version["artifact"]["sha256"], sha256(THEME));
    assert_eq!(version["artifact"]["size"], THEME.len());
    assert_eq!(version["requires"]["theme_format"], 1);
    assert_eq!(version["published"], "2026-10-25");

    // A second version goes first; the same version again is refused.
    let out = w.rich(&[
        "plugin",
        "publish",
        theme.to_str().unwrap(),
        "--url",
        "https://example.test/releases/nord-2.ini",
        "--version",
        "2.0.0",
        "--listing",
        output.to_str().unwrap(),
    ]);
    assert_code(&out, 0);
    let listing: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(listing["versions"][0]["version"], "2.0.0");
    assert_eq!(listing["versions"][1]["version"], "1.0.0");
    let again = [
        "plugin",
        "publish",
        theme.to_str().unwrap(),
        "--url",
        "https://example.test/releases/nord-2.ini",
        "--version",
        "2.0.0",
        "--listing",
        output.to_str().unwrap(),
    ];
    assert_code(&w.rich(&again), 4);

    // Plain HTTP, a theme that does not parse, and a crate are refused.
    let mut http = again.to_vec();
    http[4] = "http://example.test/releases/nord.ini";
    assert_code(&w.rich(&http), 2);
    std::fs::write(&theme, b"no section\n").unwrap();
    let out = w.rich(&[
        "plugin",
        "publish",
        theme.to_str().unwrap(),
        "--url",
        "https://example.test/releases/nord.ini",
        "--version",
        "3.0.0",
        "--listing",
        output.to_str().unwrap(),
    ]);
    assert_code(&out, 4);
}

/// rs-rich-marketplace restates micro's pack schemas so it need not build
/// rs-rich-micro; the two must agree.
#[cfg(feature = "art")]
#[test]
fn the_marketplace_reads_the_micro_pack_schema_micro_writes() {
    assert_eq!(
        rich_micro::package::SCHEMA_VERSION,
        rich_marketplace::MICRO_SCHEMA_VERSION
    );
    assert_eq!(
        rich_micro::package::SCHEMA_VERSIONS,
        rich_marketplace::MICRO_SCHEMA_VERSIONS
    );
}

#[cfg(feature = "wasm-plugins")]
mod wasm {
    use super::*;

    fn markdown(w: &World) -> Output {
        std::fs::write(
            w.root.join("doc.md"),
            "# Doc\n\n```shout\nhello there\n```\n",
        )
        .unwrap();
        w.rich(&["-m", "doc.md"])
    }

    fn shouted(out: &Output) -> bool {
        text(&out.stdout)
            .lines()
            .any(|l| l.trim_end() == "hello there")
    }

    #[test]
    fn an_installed_plugin_loads_without_the_flag_until_disabled_or_changed() {
        let w = world();
        assert!(!shouted(&markdown(&w)));
        let out = w.plugin(&["install", "shout", "--yes", "--report", "json"]);
        assert_code(&out, 0);
        let report: Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(report["result"]["installed"][0]["version"], "0.1.0");
        assert_eq!(report["result"]["installed"][0]["kind"], "wasm-plugin");

        let out = markdown(&w);
        assert_code(&out, 0);
        assert!(shouted(&out), "{}", text(&out.stdout));
        let out = w.rich(&["plugins", "list"]);
        assert!(
            text(&out.stdout)
                .lines()
                .any(|l| l.contains("shout") && l.contains("wasm")),
            "{}",
            text(&out.stdout)
        );

        assert_code(&w.plugin(&["disable", "shout"]), 0);
        assert!(!shouted(&markdown(&w)));
        assert_code(&w.plugin(&["enable", "shout"]), 0);
        assert!(shouted(&markdown(&w)));

        // A changed file is refused at load, with a warning; the render
        // still runs.
        let file = w.plugins.join("shout/shout-0.1.0.wasm");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.push(0);
        std::fs::write(&file, bytes).unwrap();
        let out = markdown(&w);
        assert_code(&out, 0);
        assert!(!shouted(&out));
        assert!(
            text(&out.stderr).contains("shout is not loaded"),
            "{}",
            text(&out.stderr)
        );
        assert_code(&w.plugin(&["verify"]), 5);
    }

    /// The official WASM plugin installs as listed and runs on the next
    /// run without --plugin: its transforms and its `loud` fence.
    #[test]
    fn the_official_textcase_plugin_installs_and_runs() {
        let w = world();
        let out = w.plugin(&["install", "textcase", "--yes"]);
        assert_code(&out, 0);
        assert!(
            text(&out.stdout).contains("official"),
            "{}",
            text(&out.stdout)
        );
        let out = w.rich(&["--transform", "upcase", "-p", "from the marketplace"]);
        assert_code(&out, 0);
        assert!(text(&out.stdout).contains("FROM THE MARKETPLACE"));
        std::fs::write(w.root.join("loud.md"), "```loud\nhello there\n```\n").unwrap();
        let out = w.rich(&["-m", "loud.md"]);
        assert_code(&out, 0);
        assert!(
            text(&out.stdout).contains("HELLO THERE"),
            "{}",
            text(&out.stdout)
        );
    }

    #[test]
    fn the_sandbox_checks_the_manifest_against_the_listing() {
        let mut w = world();
        // The 0.1.0 artifact's manifest says 0.0.9.
        let wrong = shout("0.0.9");
        std::fs::write(
            w.market
                .dir
                .join("artifacts/example.test/releases/shout-0.1.0.wasm"),
            &wrong,
        )
        .unwrap();
        let listing = w.market.listing_mut("shout");
        listing["versions"][0]["artifact"]["sha256"] = json!(sha256(&wrong));
        listing["versions"][0]["artifact"]["size"] = json!(wrong.len());
        w.market.publish(2);
        let out = w.plugin(&["install", "shout", "--yes"]);
        assert_code(&out, 4);
        assert!(
            text(&out.stderr).contains("manifest's version is 0.0.9"),
            "{}",
            text(&out.stderr)
        );
        assert!(!w.plugins.join("shout").exists());
    }

    #[test]
    fn publish_reads_a_wasm_plugins_manifest() {
        let w = world();
        let module = w.root.join("shout.wasm");
        std::fs::write(&module, shout("0.1.0")).unwrap();
        let output = w.root.join("shout.json");
        let out = w.rich(&[
            "plugin",
            "publish",
            module.to_str().unwrap(),
            "--url",
            "https://github.com/example/rich-shout/releases/download/v0.1.0/shout.wasm",
            "--source-revision",
            "e26c737c5e9741d94abfea61e9d2065c6b59f2e5",
            "--license",
            "MIT",
            "--repository",
            "https://github.com/example/rich-shout",
            "--output",
            output.to_str().unwrap(),
        ]);
        assert_code(&out, 0);
        let listing: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        assert_eq!(listing["id"], "shout");
        assert_eq!(listing["description"], "Upper-cases text and shouts fences");
        let version = &listing["versions"][0];
        assert_eq!(version["version"], "0.1.0");
        assert_eq!(version["requires"]["abi"], "1.0");
        assert_eq!(version["capabilities"][1]["kind"], "fence-markup");
        assert_eq!(version["permissions"], json!([]));
        // Without the revision, refused.
        let out = w.rich(&[
            "plugin",
            "publish",
            module.to_str().unwrap(),
            "--url",
            "https://example.test/shout.wasm",
            "--listing",
            output.to_str().unwrap(),
        ]);
        assert_code(&out, 2);
    }
}

/// The official micro packs install from the marketplace as listed, and
/// load into micro's user layer from the install directory.
#[cfg(feature = "art")]
#[test]
fn the_official_micro_packs_install_and_load_in_micro() {
    let w = world();
    for (name, _) in official::PACKS {
        assert_code(&w.plugin(&["install", name, "--yes"]), 0);
    }
    assert_code(&w.plugin(&["verify"]), 0);
    let out = w.rich(&["micro", "packs", "--report", "json"]);
    assert_code(&out, 0);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    for (name, version) in official::PACKS {
        let file = w.plugins.join(format!("{name}/{name}-{version}.richmicro"));
        assert!(
            report["packs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["layer"] == "user"
                    && p["name"] == name
                    && p["path"] == file.to_str().unwrap()),
            "{name}: {report}"
        );
    }
}

/// A micro pack installed from the marketplace is loaded on the next run
/// with no other step: its `:micro:` names expand. Disabled, or changed on
/// disk since it was installed, it is not loaded.
#[cfg(feature = "art")]
#[test]
fn an_installed_micro_pack_loads_until_disabled_or_changed() {
    let w = world();
    let flag = |w: &World| {
        let out = w.rich(&["-p", "--emoji", "a :micro:team/flag: b"]);
        assert_code(&out, 0);
        (text(&out.stdout), text(&out.stderr))
    };
    assert_eq!(flag(&w).0, "a :micro:team/flag: b\n");
    assert_code(&w.plugin(&["install", "team", "--yes"]), 0);
    assert_eq!(flag(&w).0, "a 🚩 b\n");
    let out = w.rich(&["micro", "packs"]);
    assert!(text(&out.stdout).contains("team"), "{}", text(&out.stdout));

    assert_code(&w.plugin(&["disable", "team"]), 0);
    assert_eq!(flag(&w).0, "a :micro:team/flag: b\n");
    assert_code(&w.plugin(&["enable", "team"]), 0);
    assert_eq!(flag(&w).0, "a 🚩 b\n");

    let file = w.plugins.join("team/team-1.0.0.richmicro");
    let mut bytes = std::fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&file, bytes).unwrap();
    let (stdout, stderr) = flag(&w);
    assert_eq!(stdout, "a :micro:team/flag: b\n");
    assert!(stderr.contains("micro pack team is not loaded"), "{stderr}");
}

/// An installed, enabled theme is what `--theme ID` selects when the
/// config has no theme of that name. The config's own theme wins a clash;
/// a disabled theme is not found, and one whose file changed on disk is
/// not used, with a warning.
#[test]
fn an_installed_theme_is_selected_by_theme_until_disabled_or_changed() {
    let w = world();
    // The exported page carries the resolved styles; colour is kept.
    let render = |w: &World, extra: &[&str]| {
        let mut args = vec!["--print", "[alert]x[/]", "--export-html", "out.html"];
        args.extend(extra);
        let out = w.command(&args).env_remove("NO_COLOR").output().unwrap();
        let page = std::fs::read_to_string(w.root.join("out.html")).unwrap_or_default();
        let _ = std::fs::remove_file(w.root.join("out.html"));
        (out, page)
    };
    const MAGENTA: &str = "color: #800080";

    let (out, _) = render(&w, &["--theme", "dusk"]);
    assert_code(&out, 2);
    let stderr = text(&out.stderr);
    assert!(stderr.contains("unknown theme \"dusk\""), "{stderr}");
    assert!(stderr.contains("rich plugin search"), "{stderr}");

    assert_code(&w.plugin(&["install", "dusk", "--yes"]), 0);
    let (out, page) = render(&w, &["--theme", "dusk"]);
    assert_code(&out, 0);
    assert!(page.contains(MAGENTA), "{page}");
    assert!(text(&out.stderr).is_empty(), "{}", text(&out.stderr));
    // Not selected, it does nothing.
    let (out, page) = render(&w, &[]);
    assert_code(&out, 0);
    assert!(!page.contains(MAGENTA), "{page}");
    // `--theme-style` still overrides its bindings.
    let (_, page) = render(&w, &["--theme", "dusk", "--theme-style", "alert=green"]);
    assert!(
        page.contains("color: #008000") && !page.contains(MAGENTA),
        "{page}"
    );

    // A config theme of the same name wins.
    std::fs::write(w.root.join("rich.toml"), "[themes.dusk]\nalert = 'blue'\n").unwrap();
    let (out, page) = render(&w, &["--theme", "dusk"]);
    assert_code(&out, 0);
    assert!(
        page.contains("color: #000080") && !page.contains(MAGENTA),
        "{page}"
    );
    // A config's own `theme = "..."` names only a config theme: an unknown
    // one is ignored, with a warning (#963 item 5).
    std::fs::write(w.root.join("rich.toml"), "[defaults]\ntheme = 'dusk'\n").unwrap();
    let (out, page) = render(&w, &[]);
    assert_code(&out, 0);
    assert!(!page.contains(MAGENTA), "{page}");
    assert!(
        text(&out.stderr).contains("unknown theme \"dusk\""),
        "{}",
        text(&out.stderr)
    );
    std::fs::remove_file(w.root.join("rich.toml")).unwrap();
    // And with no config at all.
    let (out, page) = render(&w, &["--no-config", "--theme", "dusk"]);
    assert_code(&out, 0);
    assert!(page.contains(MAGENTA), "{page}");

    assert_code(&w.plugin(&["disable", "dusk"]), 0);
    let (out, _) = render(&w, &["--theme", "dusk"]);
    assert_code(&out, 2);
    assert!(
        text(&out.stderr).contains("unknown theme"),
        "{}",
        text(&out.stderr)
    );
    assert_code(&w.plugin(&["enable", "dusk"]), 0);
    assert_code(&render(&w, &["--theme", "dusk"]).0, 0);

    std::fs::write(
        w.plugins.join("dusk/dusk-0.3.0.ini"),
        "[styles]\nalert = bold green\n",
    )
    .unwrap();
    let (out, page) = render(&w, &["--theme", "dusk"]);
    assert_code(&out, 2);
    assert!(!page.contains("color: #008000"), "{page}");
    let stderr = text(&out.stderr);
    assert!(stderr.contains("theme dusk is not loaded"), "{stderr}");
    assert!(stderr.contains("unknown theme"), "{stderr}");
}

/// `publish` takes a new micro pack listing's description, license and
/// author from its `pack.json` when the command line gives none.
#[cfg(feature = "art")]
#[test]
fn publish_fills_a_micro_packs_listing_from_its_pack_json() {
    let w = world();
    let file = w.root.join("team-1.0.0.richmicro");
    std::fs::write(&file, team_pack()).unwrap();
    let output = w.root.join("team.json");
    let out = w.rich(&[
        "plugin",
        "publish",
        file.to_str().unwrap(),
        "--url",
        "https://github.com/example/team-icons/releases/download/v1.0.0/team-1.0.0.richmicro",
        "--repository",
        "https://github.com/example/team-icons",
        "--output",
        output.to_str().unwrap(),
    ]);
    assert_code(&out, 0);
    let listing: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(listing["description"], "The team's flag");
    assert_eq!(listing["license"], "CC0-1.0");
    assert_eq!(listing["authors"], json!(["The Team"]));
    assert_eq!(
        listing["versions"][0]["capabilities"],
        json!([{"kind": "asset", "name": "team/flag"}])
    );

    // The command line still wins.
    let out = w.rich(&[
        "plugin",
        "publish",
        file.to_str().unwrap(),
        "--url",
        "https://github.com/example/team-icons/releases/download/v1.0.0/team-1.0.0.richmicro",
        "--repository",
        "https://github.com/example/team-icons",
        "--description",
        "Flags",
        "--license",
        "MIT",
        "--author",
        "Someone",
        "--output",
        output.to_str().unwrap(),
    ]);
    assert_code(&out, 0);
    let listing: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(listing["description"], "Flags");
    assert_eq!(listing["license"], "MIT");
    assert_eq!(listing["authors"], json!(["Someone"]));
}

/// Write the fixture marketplace to `$RICH_TEST_MARKETPLACE`, for the CI
/// job that installs from it with the built binary.
#[test]
#[ignore = "writes the CI compatibility job's marketplace"]
fn write_test_marketplace() {
    let dir = PathBuf::from(
        std::env::var_os("RICH_TEST_MARKETPLACE")
            .expect("set RICH_TEST_MARKETPLACE to a directory"),
    );
    let _ = std::fs::remove_dir_all(&dir);
    Market::write(&dir);
    println!("wrote the test marketplace to {}", dir.display());
}

/// `keys-N.json` naming `main` and `backup`, revoking `revoked`.
fn keys_json_for(generation: u64, main: &Pair, backup: &Pair, revoked: &[&Pair]) -> Vec<u8> {
    let revoked: Vec<&str> = revoked.iter().map(|p| p.id.as_str()).collect();
    serde_json::to_vec_pretty(&json!({
        "schema_version": 1,
        "generation": generation,
        "main": {"id": main.id, "public_key": main.public},
        "backup": {"id": backup.id, "public_key": backup.public},
        "revoked": revoked,
    }))
    .unwrap()
}

/// Sign `dir`'s `index.json` (at `serial`) with test key `name`.
fn sign_index(dir: &Path, name: &str, serial: u64) {
    let index = std::fs::read(dir.join("index.json")).unwrap();
    let signature = pair(name).sign(
        &index,
        &format!("rs-rich-marketplace index serial={serial}"),
    );
    std::fs::write(dir.join("index.json.minisig"), signature).unwrap();
}

/// Generation 2: the backup key alone revokes the main key and names
/// `gen2-main`; the index is signed by the new main key.
fn rotate_to_generation_2(market: &Market) {
    let next = keys_json_for(
        2,
        &pair("gen2-main"),
        &pair("gen1-backup"),
        &[&pair("gen1-main")],
    );
    let keys = market.dir.join("keys");
    std::fs::write(keys.join("keys-2.json"), &next).unwrap();
    let signature = pair("gen1-backup").sign(&next, "rs-rich-marketplace keys generation=2");
    std::fs::write(keys.join("keys-2.json.backup.minisig"), signature).unwrap();
    sign_index(&market.dir, "gen2-main", market.serial);
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_location_withholding_newer_keys_cannot_bring_back_a_revoked_key() {
    let w = world();
    rotate_to_generation_2(&w.market);
    let out = w.plugin(&["search"]);
    assert_code(&out, 0);
    assert!(
        text(&out.stderr).contains("was revoked and replaced"),
        "{}",
        text(&out.stderr)
    );

    // Another location with the same trust root that never serves
    // keys-2.json, and an index signed by the key it revoked.
    let stale = w.root.join("stale");
    copy_dir(&w.market.dir, &stale);
    for name in ["keys-2.json", "keys-2.json.backup.minisig"] {
        std::fs::remove_file(stale.join("keys").join(name)).unwrap();
    }
    sign_index(&stale, "gen1-main", w.market.serial);
    let keys = w.keys();
    let out = w.rich(&[
        "plugin",
        "search",
        "--marketplace",
        stale.to_str().unwrap(),
        "--marketplace-keys",
        keys.to_str().unwrap(),
    ]);
    assert_code(&out, 4);
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("was revoked by keys generation 2") && stderr.contains("withholding"),
        "{stderr}"
    );
}

/// `state.json` in `w`'s install directory.
fn state_json(w: &World) -> Value {
    serde_json::from_slice(&std::fs::read(w.plugins.join("marketplace.state.json")).unwrap())
        .unwrap()
}

/// A copy of `w`'s market without generation 2, its index at `serial`
/// signed by generation 1's main key.
fn without_generation_2(w: &World, name: &str, serial: u64) -> PathBuf {
    let dir = w.root.join(name);
    copy_dir(&w.market.dir, &dir);
    for file in ["keys-2.json", "keys-2.json.backup.minisig"] {
        let _ = std::fs::remove_file(dir.join("keys").join(file));
    }
    let index = dir.join("index.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    value["serial"] = json!(serial);
    std::fs::write(&index, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    sign_index(&dir, "gen1-main", serial);
    dir
}

/// A verified generation is remembered whatever the location serves after
/// it: an index not yet signed again, none at all, or a later generation
/// that does not verify.
#[test]
fn a_revocation_is_kept_when_the_index_is_refused() {
    for (after, code) in [("old index", 4), ("no index", 3), ("bad keys-3", 4)] {
        let w = world();
        rotate_to_generation_2(&w.market);
        match after {
            "old index" => sign_index(&w.market.dir, "gen1-main", w.market.serial),
            "no index" => std::fs::remove_file(w.market.dir.join("index.json")).unwrap(),
            _ => std::fs::write(w.market.dir.join("keys/keys-3.json"), b"{}").unwrap(),
        }
        let out = w.plugin(&["search"]);
        assert_code(&out, code);
        // Said now: the next run starts from generation 2 and has no news.
        assert!(
            text(&out.stderr).contains("was revoked and replaced"),
            "{after}: {}",
            text(&out.stderr)
        );

        let healthy = world();
        let stale = without_generation_2(&healthy, "stale", 9);
        let out = plugin_at(&w, &stale, &["search"]);
        assert_code(&out, 4);
        assert!(
            text(&out.stderr).contains("was revoked by keys generation 2"),
            "{after}: {}",
            text(&out.stderr)
        );
    }
}

/// The remembered serial counts only while the key that signed it is
/// trusted: once that key is revoked, the new key's indexes start over.
#[test]
fn a_serial_signed_by_a_revoked_key_is_not_remembered() {
    // As this release writes the state, and as 0.1.1 did (no key id).
    for keyed in [true, false] {
        let mut w = world();
        w.market.publish(u64::MAX);
        assert_code(&w.plugin(&["search"]), 0);
        let root = pair("gen1-main").id.clone();
        let mut state = state_json(&w);
        assert_eq!(state["accepted"][&root]["key"], root, "{state}");
        if !keyed {
            state["accepted"][&root]
                .as_object_mut()
                .unwrap()
                .remove("key");
            std::fs::write(
                w.plugins.join("marketplace.state.json"),
                serde_json::to_vec_pretty(&state).unwrap(),
            )
            .unwrap();
        }
        // Without a revocation the memory holds.
        w.market.publish(5);
        assert_code(&w.plugin(&["search"]), 4);

        // The revocation first arrives with an index still to be signed.
        rotate_to_generation_2(&w.market);
        sign_index(&w.market.dir, "gen1-main", 5);
        assert_code(&w.plugin(&["search"]), 4);
        sign_index(&w.market.dir, "gen2-main", 5);
        assert_code(&w.plugin(&["search"]), 0);
        let state = state_json(&w);
        assert_eq!(state["accepted"][&root]["serial"], 5, "{state}");
        assert_eq!(
            state["accepted"][&root]["key"],
            pair("gen2-main").id,
            "{state}"
        );

        // The new key's serials are remembered as before.
        w.market.publish(4);
        sign_index(&w.market.dir, "gen2-main", 4);
        let out = w.plugin(&["search"]);
        assert_code(&out, 4);
        assert!(
            text(&out.stderr).contains("rollback"),
            "{}",
            text(&out.stderr)
        );
        // And the revoked key's index is refused.
        let old = without_generation_2(&w, "old", u64::MAX);
        assert_code(&plugin_at(&w, &old, &["search"]), 4);
    }
}

/// A location's memory from before 0.1.0, signed by a key revoked since,
/// does not take the place of the current key's, however high its serial.
#[test]
fn a_revoked_keys_old_memory_does_not_displace_the_current_keys() {
    let mut w = world();
    rotate_to_generation_2(&w.market);
    w.market.publish(10);
    sign_index(&w.market.dir, "gen2-main", 10);
    assert_code(&w.plugin(&["search"]), 0);
    let root = pair("gen1-main").id.clone();
    let mut state = state_json(&w);
    assert_eq!(state["accepted"][&root]["serial"], 10, "{state}");
    let location = format!(
        "file://{}",
        std::fs::canonicalize(&w.market.dir).unwrap().display()
    );
    state["marketplaces"][&location] = json!({"serial": 100, "sha256": "1".repeat(64)});
    std::fs::write(
        w.plugins.join("marketplace.state.json"),
        serde_json::to_vec_pretty(&state).unwrap(),
    )
    .unwrap();
    w.market.publish(1);
    sign_index(&w.market.dir, "gen2-main", 1);
    let out = w.plugin(&["search"]);
    assert_code(&out, 4);
    let said = text(&out.stderr);
    assert!(said.contains("rollback"), "{said}");
    assert_eq!(state_json(&w)["accepted"][&root]["serial"], 10);
}

#[test]
fn the_state_file_cannot_add_a_trusted_key() {
    let w = world();
    // The index is signed by a key no generation of the trust root names.
    sign_index(&w.market.dir, "stranger", w.market.serial);
    let (main, backup, stranger) = (pair("gen1-main"), pair("gen1-backup"), pair("stranger"));
    let forged = keys_json_for(2, &stranger, &backup, &[&main]);
    let location = format!(
        "file://{}",
        std::fs::canonicalize(&w.market.dir).unwrap().display()
    );
    std::fs::create_dir_all(&w.plugins).unwrap();
    let state = w.plugins.join("marketplace.state.json");
    let refused = |what: &str| {
        let out = w.plugin(&["search"]);
        assert_code(&out, 4);
        assert!(
            text(&out.stderr).contains("signed by key"),
            "{what}: {}",
            text(&out.stderr)
        );
        text(&out.stderr)
    };

    // The cached generation as 0.0.23 wrote it: a key set and its root's id,
    // which nothing can verify.
    let keys: Value = serde_json::from_slice(&forged).unwrap();
    let old = json!({
        "schema_version": 1,
        "disabled": [],
        "marketplaces": {location.clone(): {"keys": keys, "root": main.id}},
        "yanked": {},
    });
    std::fs::write(&state, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
    refused("a cached key set");

    // A cached chain whose signatures are the stranger's: verified from the
    // root, it is refused and dropped.
    let chain = json!({
        "schema_version": 1,
        "disabled": [],
        "marketplaces": {},
        "key_chains": {main.id.clone(): [{
            "keys": String::from_utf8(forged.clone()).unwrap(),
            "main_signature": stranger.sign(&forged, "rs-rich-marketplace keys generation=2"),
            "backup_signature": stranger.sign(&forged, "rs-rich-marketplace keys generation=2"),
        }]},
        "yanked": {},
    });
    std::fs::write(&state, serde_json::to_vec_pretty(&chain).unwrap()).unwrap();
    let stderr = refused("a forged chain");
    assert!(
        stderr.contains("does not verify from the trust root"),
        "{stderr}"
    );
    let saved: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert!(
        saved
            .get("key_chains")
            .is_none_or(|c| c.get(&main.id).is_none()),
        "{saved}"
    );
}

#[test]
fn a_verified_chain_is_kept_and_verified_again() {
    let w = world();
    rotate_to_generation_2(&w.market);
    assert_code(&w.plugin(&["search"]), 0);
    let state = w.plugins.join("marketplace.state.json");
    let saved: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let main = pair("gen1-main");
    assert_eq!(
        saved["key_chains"][&main.id].as_array().unwrap().len(),
        1,
        "{saved}"
    );
    // Gone from the location now, the cached generation still verifies:
    // the index signed by the new main key is accepted.
    std::fs::remove_file(w.market.dir.join("keys/keys-2.json")).unwrap();
    let out = w.plugin(&["search"]);
    assert_code(&out, 0);
    assert!(
        !text(&out.stderr).contains("warning"),
        "{}",
        text(&out.stderr)
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&w.plugins).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
