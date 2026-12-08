//! A listing, `packages/<id>.json`: one package and every version of it.
//!
//! [`Listing::parse`] makes the checks of `schemas/marketplace/listing.schema.json`
//! and the rules beyond it that [`scripts/validate_marketplace.py`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-marketplace-v0.1.0/scripts/validate_marketplace.py) makes, so
//! the client refuses what the marketplace's CI refuses. As the design says,
//! within a schema version it reads, a client ignores keys it does not know.
//! One deliberate difference: a value a newer release may add within
//! schema 1 (a WASM or crate capability kind, a permission) is kept when
//! this release does not know it, and resolution skips that version as
//! needing a newer host, rather than refusing the listing. An unknown kind
//! or tier is still refused: a new kind is refused per listing (callers
//! skip it), and a new tier changes what a user is told to trust.

use std::cmp::Ordering;
use std::fmt;

use semver::{Version, VersionReq};
use serde_json::{Map, Value};

use crate::error::ListingError;
use crate::util::{is_lower_hex, parse_date, parse_json};

/// The listing format to write for a package that is not a crate: every
/// release reads it. A crate's listing is written in schema 2, whose
/// `requires.plugin_api` is a Cargo version requirement; see
/// [`LISTING_SCHEMA_VERSIONS`].
pub const LISTING_SCHEMA_VERSION: u64 = 1;

/// Every listing format this release reads: 1, and 2, which differs only in
/// a crate's `requires.plugin_api` (a Cargo version requirement on
/// rs-rich-plugin-api instead of schema 1's integer).
pub const LISTING_SCHEMA_VERSIONS: [u64; 2] = [1, 2];

/// Repositories under this prefix may be listed as `official`.
pub const OFFICIAL_PREFIX: &str = "https://github.com/buchochelliq-labs/";

/// What a package is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// A Cargo crate: listed only, never installed.
    Crate,
    /// A sandboxed WASM module.
    WasmPlugin,
    /// A micro asset pack.
    MicroPack,
    /// An upstream `[styles]` theme file.
    Theme,
    /// A coding agent that speaks the Agent Client Protocol (ACP): its
    /// launch command, for clients such as Cornacai. Listed only: what to
    /// install is the listing's install hint, for the user to follow.
    Agent,
}

impl Kind {
    /// The name a listing uses.
    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::Crate => "crate",
            Kind::WasmPlugin => "wasm-plugin",
            Kind::MicroPack => "micro-pack",
            Kind::Theme => "theme",
            Kind::Agent => "agent",
        }
    }

    /// The kind a listing's name spells.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Kind::Crate,
            Kind::WasmPlugin,
            Kind::MicroPack,
            Kind::Theme,
            Kind::Agent,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == name)
    }

    /// Whether it installs from the marketplace (all but a crate and an
    /// agent, which are listed only).
    pub const fn is_installable(self) -> bool {
        !matches!(self, Kind::Crate | Kind::Agent)
    }

    /// The largest artifact of this kind, in bytes, if bounded:
    /// `WasmLimits::default().module_bytes`, micro's
    /// `Limits::default().max_archive_bytes` and the CLI's theme file limit.
    pub const fn max_artifact_bytes(self) -> Option<u64> {
        match self {
            Kind::Crate | Kind::Agent => None,
            Kind::WasmPlugin => Some(16 << 20),
            Kind::MicroPack => Some(8 << 20),
            Kind::Theme => Some(1 << 20),
        }
    }

    /// The `requires` key this kind names.
    pub const fn requires_key(self) -> &'static str {
        match self {
            Kind::Crate => "plugin_api",
            Kind::WasmPlugin => "abi",
            Kind::MicroPack => "micro_schema",
            Kind::Theme => "theme_format",
            Kind::Agent => "acp",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How far the marketplace vouches for a package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Tier {
    /// This repository's own packages.
    Official,
    /// Read and rebuilt by a maintainer.
    Reviewed,
    /// Checked by the marketplace's CI only.
    Community,
}

impl Tier {
    /// The name a listing uses.
    pub const fn as_str(self) -> &'static str {
        match self {
            Tier::Official => "official",
            Tier::Reviewed => "reviewed",
            Tier::Community => "community",
        }
    }

    /// The tier a listing's name spells.
    pub fn parse(name: &str) -> Option<Self> {
        [Tier::Official, Tier::Reviewed, Tier::Community]
            .into_iter()
            .find(|tier| tier.as_str() == name)
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a version needs from the host, by kind.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Requires {
    /// A WASM plugin's runtime ABI, `MAJOR.MINOR`.
    Abi {
        /// The ABI major version.
        major: u32,
        /// The ABI minor version it needs.
        minor: u32,
    },
    /// A crate's requirement on the rs-rich-plugin-api crate it is built
    /// against, as Cargo writes one (`^0.1`). Listing schema 2 states it;
    /// schema 1's integer `PLUGIN_API_VERSION` reads as the crate versions
    /// it stood for: `1` as `^0.0`, `2` as `^0.1`, and `N` from 3 as
    /// `^(N - 2)`.
    PluginApi(VersionReq),
    /// A micro pack's `pack.json` schema.
    MicroSchema(u64),
    /// A theme's format.
    ThemeFormat(u64),
    /// An agent's Agent Client Protocol version.
    Acp(u64),
}

/// Where a version's file is and what it hashes to.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Artifact {
    /// An `https://` URL.
    pub(crate) url: String,
    /// Lowercase hex SHA-256.
    pub(crate) sha256: String,
    /// Bytes.
    pub(crate) size: u64,
}

impl Artifact {
    /// An `https://` URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Lowercase hex SHA-256.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Bytes.
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// One thing a version adds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Capability {
    /// The capability's kind.
    pub(crate) kind: String,
    /// Its name.
    pub(crate) name: String,
}

impl Capability {
    /// The capability's kind.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// One version of a package.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListedVersion {
    /// The version.
    pub(crate) version: Version,
    /// `YYYY-MM-DD`.
    pub(crate) published: String,
    /// What it needs from the host.
    pub(crate) requires: Requires,
    /// Its file.
    pub(crate) artifact: Artifact,
    /// The source revision it was built from, if the listing names one.
    pub(crate) source_revision: Option<String>,
    /// What it adds.
    pub(crate) capabilities: Vec<Capability>,
    /// The permissions it asks for.
    pub(crate) permissions: Vec<String>,
    /// The reason, when the version is yanked.
    pub(crate) yanked: Option<String>,
}

impl ListedVersion {
    /// The version.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// The day it was listed, `YYYY-MM-DD`.
    pub fn published(&self) -> &str {
        &self.published
    }

    /// What it needs from the host.
    pub fn requires(&self) -> &Requires {
        &self.requires
    }

    /// Its file.
    pub fn artifact(&self) -> &Artifact {
        &self.artifact
    }

    /// The source revision it was built from, if the listing names one.
    pub fn source_revision(&self) -> Option<&str> {
        self.source_revision.as_deref()
    }

    /// What it adds.
    pub fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    /// The permissions it asks for.
    pub fn permissions(&self) -> &[String] {
        &self.permissions
    }

    /// The reason, when the version is yanked.
    pub fn yanked(&self) -> Option<&str> {
        self.yanked.as_deref()
    }

    /// Whether it is withdrawn.
    pub fn is_yanked(&self) -> bool {
        self.yanked.is_some()
    }
}

/// For a crate: its name on crates.io and the features that enable the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CrateInfo {
    /// The crate's name on crates.io.
    pub(crate) name: String,
    /// The features that enable the plugin.
    pub(crate) features: Vec<String>,
}

impl CrateInfo {
    /// The crate's name on crates.io.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The features that enable the plugin.
    pub fn features(&self) -> &[String] {
        &self.features
    }
}

/// For an agent: how a client starts it. Its environment is named, never
/// given: the values (API keys and the like) are the user's.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentInfo {
    /// The program, a bare name looked for on `PATH`.
    pub(crate) command: String,
    /// Its arguments, to speak ACP on standard input and output.
    pub(crate) args: Vec<String>,
    /// The environment variables it reads (names only).
    pub(crate) env: Vec<String>,
    /// How to install the program, for people: a command or a link.
    pub(crate) install: String,
}

impl AgentInfo {
    /// The program, a bare name looked for on `PATH`.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// Its arguments, to speak ACP on standard input and output.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// The environment variables it reads (names only).
    pub fn env(&self) -> &[String] {
        &self.env
    }

    /// How to install the program, for people: a command or a link.
    pub fn install(&self) -> &str {
        &self.install
    }

    /// The launch command: the program, then its arguments.
    pub fn argv(&self) -> Vec<String> {
        std::iter::once(self.command.clone())
            .chain(self.args.iter().cloned())
            .collect()
    }
}

/// A maintainer's pick (the optional `recommended`): the day it was
/// given and why, in at most 140 characters. Like the tier, only a
/// maintainer sets it, and it is signed with the rest of the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Recommended {
    /// `YYYY-MM-DD`.
    pub(crate) since: String,
    /// Why, in at most [`MAX_RECOMMENDED_NOTE`] characters.
    pub(crate) note: String,
}

impl Recommended {
    /// The day it was given, `YYYY-MM-DD`.
    pub fn since(&self) -> &str {
        &self.since
    }

    /// Why, in at most [`MAX_RECOMMENDED_NOTE`] characters.
    pub fn note(&self) -> &str {
        &self.note
    }
}

/// The longest `recommended.note`, in characters.
pub const MAX_RECOMMENDED_NOTE: usize = 140;

/// One package and every version ever listed, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    /// The listing format it is written in: one of
    /// [`LISTING_SCHEMA_VERSIONS`].
    pub(crate) schema_version: u64,
    /// The package id.
    pub(crate) id: String,
    /// What kind of package it is.
    pub(crate) kind: Kind,
    /// Its display name.
    pub(crate) name: String,
    /// A one-line description.
    pub(crate) description: String,
    /// Its tier, which only a maintainer sets.
    pub(crate) tier: Tier,
    /// Its licence, as the listing states it.
    pub(crate) license: String,
    /// Its authors.
    pub(crate) authors: Vec<String>,
    /// Its source repository's URL.
    pub(crate) repository: String,
    /// Its home page, if it has one.
    pub(crate) homepage: Option<String>,
    /// Search keywords.
    pub(crate) keywords: Vec<String>,
    /// For a crate: its crates.io name and features.
    pub(crate) crate_info: Option<CrateInfo>,
    /// For an agent: its launch command and install hint.
    pub(crate) agent: Option<AgentInfo>,
    /// A maintainer's pick, when it is one.
    pub(crate) recommended: Option<Recommended>,
    /// Every version ever listed, newest first.
    pub(crate) versions: Vec<ListedVersion>,
}

impl Listing {
    /// Read and check a listing file that no index vouches for: a draft,
    /// as `rich plugin publish` writes and checks one. It is checked as
    /// [`VerifiedIndex::read_listing`](crate::VerifiedIndex::read_listing)
    /// checks one, except for its hash and id against an index; and so
    /// nothing installs or records it, which takes a
    /// [`VerifiedListing`](crate::VerifiedListing).
    ///
    /// # Security
    ///
    /// No index vouches for the result: no hash is checked and the tier is
    /// as the file claims. Show it as a draft, never as a listing.
    pub fn parse_unverified(bytes: &[u8]) -> Result<Listing, ListingError> {
        let value = parse_json(bytes).map_err(|e| ListingError::Json {
            message: e.message,
            source: e.source,
        })?;
        let map = value
            .as_object()
            .ok_or_else(|| invalid("$", "not a JSON object"))?;
        let schema = match map.get("schema_version") {
            Some(v) => match v.as_u64() {
                Some(version) if LISTING_SCHEMA_VERSIONS.contains(&version) => version,
                Some(other) => return Err(ListingError::UnsupportedSchema(other)),
                None => return Err(invalid("schema_version", "not an integer")),
            },
            None => return Err(invalid("schema_version", "missing")),
        };
        let kind_name = string(map, "kind", "kind")?;
        let kind = Kind::parse(kind_name)
            .ok_or_else(|| ListingError::UnknownKind(kind_name.to_string()))?;
        let id = string(map, "id", "id")?;
        if !crate::util::is_valid_name(id) {
            return Err(invalid("id", "not a valid package id"));
        }
        if kind == Kind::MicroPack && !is_micro_segment(id) {
            return Err(invalid(
                "id",
                "a micro pack's id is a micro name segment (no '.')",
            ));
        }
        let tier_name = string(map, "tier", "tier")?;
        let tier = Tier::parse(tier_name)
            .ok_or_else(|| invalid("tier", &format!("unknown tier {tier_name:?}")))?;
        let license = string(map, "license", "license")?;
        if license.is_empty() || license.chars().count() > 256 {
            return Err(invalid("license", "must be 1 to 256 characters"));
        }
        let authors = optional_list(map, "authors", 32, |text, at| {
            line(text, at).map(str::to_string)
        })?;
        let keywords = optional_list(map, "keywords", 8, |text, at| {
            if is_keyword(text) {
                Ok(text.to_string())
            } else {
                Err(invalid(at, "not a keyword (a-z, 0-9 and '-', at most 32)"))
            }
        })?;
        if has_duplicates(&keywords) {
            return Err(invalid("keywords", "listed twice"));
        }
        let repository = https_url(string(map, "repository", "repository")?, "repository")?;
        let homepage = match map.get("homepage") {
            None => None,
            Some(Value::String(url)) => Some(https_url(url, "homepage")?.to_string()),
            Some(_) => return Err(invalid("homepage", "not a string")),
        };
        let crate_info = match (kind, map.get("crate")) {
            (Kind::Crate, Some(value)) => Some(crate_info(value)?),
            (Kind::Crate, None) => return Err(invalid("crate", "required for a crate")),
            (_, Some(_)) => return Err(invalid("crate", "only for a crate")),
            (_, None) => None,
        };
        let agent = match (kind, map.get("agent")) {
            (Kind::Agent, Some(value)) => Some(agent_info(value)?),
            (Kind::Agent, None) => return Err(invalid("agent", "required for an agent")),
            (_, Some(_)) => return Err(invalid("agent", "only for an agent")),
            (_, None) => None,
        };
        let recommended = match map.get("recommended") {
            None => None,
            Some(value) => Some(recommended(value)?),
        };
        let versions = map
            .get("versions")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("versions", "missing or not an array"))?;
        if versions.is_empty() || versions.len() > 1000 {
            return Err(invalid("versions", "must list 1 to 1000 versions"));
        }
        let versions = versions
            .iter()
            .enumerate()
            .map(|(i, v)| version(schema, kind, v, &format!("versions[{i}]")))
            .collect::<Result<Vec<_>, _>>()?;
        let listing = Listing {
            schema_version: schema,
            id: id.to_string(),
            kind,
            name: line(string(map, "name", "name")?, "name")?.to_string(),
            description: line(string(map, "description", "description")?, "description")?
                .to_string(),
            tier,
            license: license.to_string(),
            authors,
            repository: repository.to_string(),
            homepage,
            keywords,
            crate_info,
            agent,
            recommended,
            versions,
        };
        listing.check_rules()?;
        Ok(listing)
    }

    /// The rules beyond the schema (the validator's `semantic_errors`).
    fn check_rules(&self) -> Result<(), ListingError> {
        for (i, entry) in self.versions.iter().enumerate() {
            let at = format!("versions[{i}]");
            for (j, earlier) in self.versions[..i].iter().enumerate() {
                if earlier.version.cmp_precedence(&entry.version) == Ordering::Equal {
                    return Err(invalid(
                        &format!("{at}.version"),
                        &format!("{} repeats versions[{j}]", entry.version),
                    ));
                }
            }
            if i > 0
                && self.versions[i - 1].version.cmp_precedence(&entry.version) != Ordering::Greater
            {
                return Err(invalid(
                    &format!("{at}.version"),
                    &format!(
                        "{} is listed after {}; list versions newest first",
                        entry.version,
                        self.versions[i - 1].version
                    ),
                ));
            }
            for (j, capability) in entry.capabilities.iter().enumerate() {
                if entry.capabilities[..j].contains(capability) {
                    return Err(invalid(
                        &format!("{at}.capabilities[{j}]"),
                        &format!(
                            "{} {:?} is declared twice",
                            capability.kind, capability.name
                        ),
                    ));
                }
            }
            if self.kind == Kind::WasmPlugin {
                let ansi = entry.capabilities.iter().any(|c| c.kind == "fence-ansi");
                let declared = entry.permissions.iter().any(|p| p == "ansi-output");
                if ansi != declared {
                    return Err(invalid(
                        &format!("{at}.permissions"),
                        "'ansi-output' is declared exactly when a fence-ansi capability is",
                    ));
                }
            }
            if let Some(info) = &self.crate_info {
                let name = &info.name;
                let expected = format!(
                    "https://static.crates.io/crates/{name}/{name}-{}.crate",
                    entry.version
                );
                if entry.artifact.url != expected {
                    return Err(invalid(
                        &format!("{at}.artifact.url"),
                        &format!("must be {expected}"),
                    ));
                }
            }
        }
        if self.tier == Tier::Official && !self.repository.starts_with(OFFICIAL_PREFIX) {
            return Err(invalid(
                "tier",
                &format!("'official' is only for packages under {OFFICIAL_PREFIX}"),
            ));
        }
        Ok(())
    }

    /// The listing format it is written in: one of
    /// [`LISTING_SCHEMA_VERSIONS`].
    pub fn schema_version(&self) -> u64 {
        self.schema_version
    }

    /// The package id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What kind of package it is.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Its display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A one-line description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Its tier, which only a maintainer sets.
    pub fn tier(&self) -> Tier {
        self.tier
    }

    /// Its licence, as the listing states it.
    pub fn license(&self) -> &str {
        &self.license
    }

    /// Its authors.
    pub fn authors(&self) -> &[String] {
        &self.authors
    }

    /// Its source repository's URL.
    pub fn repository(&self) -> &str {
        &self.repository
    }

    /// Its home page, if it has one.
    pub fn homepage(&self) -> Option<&str> {
        self.homepage.as_deref()
    }

    /// Search keywords.
    pub fn keywords(&self) -> &[String] {
        &self.keywords
    }

    /// For a crate: its crates.io name and features.
    pub fn crate_info(&self) -> Option<&CrateInfo> {
        self.crate_info.as_ref()
    }

    /// For an agent: its launch command and install hint.
    pub fn agent(&self) -> Option<&AgentInfo> {
        self.agent.as_ref()
    }

    /// A maintainer's pick, when it is one.
    pub fn recommended(&self) -> Option<&Recommended> {
        self.recommended.as_ref()
    }

    /// Every version ever listed, newest first.
    pub fn versions(&self) -> &[ListedVersion] {
        &self.versions
    }

    /// The listed version equal to `version` by SemVer precedence.
    pub fn version(&self, version: &Version) -> Option<&ListedVersion> {
        self.versions
            .iter()
            .find(|v| v.version.cmp_precedence(version) == Ordering::Equal)
    }
}

fn invalid(at: &str, message: &str) -> ListingError {
    ListingError::Invalid {
        at: at.to_string(),
        message: message.to_string(),
    }
}

fn string<'a>(map: &'a Map<String, Value>, key: &str, at: &str) -> Result<&'a str, ListingError> {
    match map.get(key) {
        Some(Value::String(text)) => Ok(text),
        Some(_) => Err(invalid(at, "not a string")),
        None => Err(invalid(at, "missing")),
    }
}

/// One line: 1 to 1024 characters, no control characters.
fn recommended(value: &Value) -> Result<Recommended, ListingError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid("recommended", "not an object"))?;
    let since = string(map, "since", "recommended.since")?;
    if parse_date(since).is_none() {
        return Err(invalid("recommended.since", "not a real day YYYY-MM-DD"));
    }
    let note = line(string(map, "note", "recommended.note")?, "recommended.note")?;
    if note.chars().count() > MAX_RECOMMENDED_NOTE {
        return Err(invalid(
            "recommended.note",
            "must be at most 140 characters",
        ));
    }
    Ok(Recommended {
        since: since.to_string(),
        note: note.to_string(),
    })
}

pub(crate) fn line<'a>(text: &'a str, at: &str) -> Result<&'a str, ListingError> {
    let count = text.chars().count();
    if count == 0 || count > 1024 {
        return Err(invalid(at, "must be 1 to 1024 characters"));
    }
    // C0, DEL and C1 (U+0080 to U+009F, such as the 8-bit CSI U+009B,
    // which some terminals act on): `char::is_control`.
    if text.chars().any(char::is_control) {
        return Err(invalid(at, "has a control character"));
    }
    Ok(text)
}

fn https_url<'a>(text: &'a str, at: &str) -> Result<&'a str, ListingError> {
    match text.strip_prefix("https://") {
        Some(rest)
            if !rest.is_empty() && text.len() <= 2048 && !text.chars().any(char::is_whitespace) =>
        {
            Ok(text)
        }
        _ => Err(invalid(at, "not an https:// URL")),
    }
}

fn optional_list<T>(
    map: &Map<String, Value>,
    key: &str,
    max: usize,
    item: impl Fn(&str, &str) -> Result<T, ListingError>,
) -> Result<Vec<T>, ListingError> {
    let Some(value) = map.get(key) else {
        return Ok(Vec::new());
    };
    let list = value
        .as_array()
        .ok_or_else(|| invalid(key, "not an array"))?;
    if list.len() > max {
        return Err(invalid(key, &format!("at most {max} entries")));
    }
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            let at = format!("{key}[{i}]");
            item(v.as_str().ok_or_else(|| invalid(&at, "not a string"))?, &at)
        })
        .collect()
}

fn has_duplicates<T: PartialEq>(items: &[T]) -> bool {
    items
        .iter()
        .enumerate()
        .any(|(i, x)| items[..i].contains(x))
}

fn is_keyword(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn is_micro_segment(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_micro_name(text: &str) -> bool {
    text.len() <= 128 && text.split('/').all(is_micro_segment)
}

fn crate_info(value: &Value) -> Result<CrateInfo, ListingError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid("crate", "not an object"))?;
    let name = string(map, "name", "crate.name")?;
    let bytes = name.as_bytes();
    let valid = !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphabetic()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-');
    if !valid {
        return Err(invalid("crate.name", "not a crate name"));
    }
    let features = optional_list(map, "features", usize::MAX, |text, at| {
        let bytes = text.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= 64
            && (bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'.' | b'-'));
        if valid {
            Ok(text.to_string())
        } else {
            Err(invalid(at, "not a Cargo feature name"))
        }
    })?;
    if has_duplicates(&features) {
        return Err(invalid("crate.features", "listed twice"));
    }
    Ok(CrateInfo {
        name: name.to_string(),
        features,
    })
}

/// A program name: a letter or digit, then letters, digits, `.`, `_`,
/// `+` and `-`, at most 128 bytes; no path.
pub(crate) fn is_program_name(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

/// An environment variable's name: upper-case letters, digits and `_`,
/// not starting with a digit, at most 128 bytes.
pub(crate) fn is_env_name(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && !bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
}

fn agent_info(value: &Value) -> Result<AgentInfo, ListingError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid("agent", "not an object"))?;
    let command = string(map, "command", "agent.command")?;
    if !is_program_name(command) {
        return Err(invalid(
            "agent.command",
            "not a program name (no path, no spaces: its arguments go in args)",
        ));
    }
    let args = optional_list(map, "args", 32, |text, at| {
        line(text, at).map(str::to_string)
    })
    .map_err(|e| prefix(e, "agent."))?;
    let env = optional_list(map, "env", 32, |text, at| {
        if is_env_name(text) {
            Ok(text.to_string())
        } else {
            Err(invalid(
                at,
                "not an environment variable name (A-Z, 0-9, _)",
            ))
        }
    })
    .map_err(|e| prefix(e, "agent."))?;
    if has_duplicates(&env) {
        return Err(invalid("agent.env", "listed twice"));
    }
    let install = line(string(map, "install", "agent.install")?, "agent.install")?;
    Ok(AgentInfo {
        command: command.to_string(),
        args,
        env,
        install: install.to_string(),
    })
}

/// `error` with its location under `prefix`.
fn prefix(error: ListingError, prefix: &str) -> ListingError {
    match error {
        ListingError::Invalid { at, message } => ListingError::Invalid {
            at: format!("{prefix}{at}"),
            message,
        },
        other => other,
    }
}

fn positive_integer(value: Option<&Value>, at: &str) -> Result<u64, ListingError> {
    value
        .and_then(Value::as_u64)
        .filter(|&n| n >= 1)
        .ok_or_else(|| invalid(at, "missing or not a positive integer"))
}

fn abi_number(text: &str) -> Option<u32> {
    let valid = !text.is_empty()
        && text.len() <= 9
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if valid { text.parse().ok() } else { None }
}

/// Schema 1's integer `plugin_api` as the requirement it stood for: the
/// number changes exactly when rs-rich-plugin-api's Cargo major does, so
/// 1 is 0.0.x, 2 is 0.1.x, and `N` from 3 is `(N - 2).x`.
fn plugin_api_from_number(number: u64) -> VersionReq {
    let text = match number {
        1 => "^0.0".to_string(),
        2 => "^0.1".to_string(),
        n => format!("^{}", n - 2),
    };
    VersionReq::parse(&text).expect("a requirement built from a number")
}

/// Schema 2's `plugin_api`: a Cargo version requirement with at least one
/// comparator, at most 256 bytes.
fn plugin_api_requirement(value: Option<&Value>, at: &str) -> Result<VersionReq, ListingError> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(at, "missing or not a string (a Cargo version requirement)"))?;
    if text.is_empty() || text.len() > 256 {
        return Err(invalid(at, "must be 1 to 256 bytes"));
    }
    let requirement = VersionReq::parse(text)
        .map_err(|e| invalid(at, &format!("not a version requirement: {e}")))?;
    if requirement.comparators.is_empty() {
        return Err(invalid(
            at,
            "matches every version; name the versions it needs",
        ));
    }
    Ok(requirement)
}

fn requires(
    schema: u64,
    kind: Kind,
    value: Option<&Value>,
    at: &str,
) -> Result<Requires, ListingError> {
    let at = format!("{at}.requires");
    let map = value
        .and_then(Value::as_object)
        .ok_or_else(|| invalid(&at, "missing or not an object"))?;
    let own = kind.requires_key();
    for other in ["abi", "plugin_api", "micro_schema", "theme_format", "acp"] {
        if other != own && map.contains_key(other) {
            return Err(invalid(&at, &format!("a {kind} does not name {other}")));
        }
    }
    let key_at = format!("{at}.{own}");
    Ok(match kind {
        Kind::WasmPlugin => {
            let text = map
                .get("abi")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(&key_at, "missing or not a string"))?;
            let (major, minor) = text
                .split_once('.')
                .and_then(|(a, b)| Some((abi_number(a)?, abi_number(b)?)))
                .ok_or_else(|| invalid(&key_at, "not MAJOR.MINOR"))?;
            Requires::Abi { major, minor }
        }
        Kind::Crate if schema == 1 => Requires::PluginApi(plugin_api_from_number(
            positive_integer(map.get(own), &key_at)?,
        )),
        Kind::Crate => Requires::PluginApi(plugin_api_requirement(map.get(own), &key_at)?),
        Kind::MicroPack => Requires::MicroSchema(positive_integer(map.get(own), &key_at)?),
        Kind::Theme => Requires::ThemeFormat(positive_integer(map.get(own), &key_at)?),
        Kind::Agent => Requires::Acp(positive_integer(map.get(own), &key_at)?),
    })
}

fn artifact(kind: Kind, value: Option<&Value>, at: &str) -> Result<Artifact, ListingError> {
    let at = format!("{at}.artifact");
    let map = value
        .and_then(Value::as_object)
        .ok_or_else(|| invalid(&at, "missing or not an object"))?;
    let url_at = format!("{at}.url");
    let url = https_url(string(map, "url", &url_at)?, &url_at)?;
    let shape = match kind {
        Kind::Crate => url.starts_with("https://static.crates.io/crates/"),
        Kind::WasmPlugin => url.ends_with(".wasm"),
        Kind::MicroPack => url.ends_with(".zip") || url.ends_with(".richmicro"),
        Kind::Theme => url.ends_with(".ini") || url.ends_with(".theme"),
        // The release the install hint installs: any HTTPS URL.
        Kind::Agent => true,
    };
    if !shape {
        return Err(invalid(
            &url_at,
            &format!("not the URL of a {kind} artifact"),
        ));
    }
    let sha_at = format!("{at}.sha256");
    let sha256 = string(map, "sha256", &sha_at)?;
    if !is_lower_hex(sha256, 64) {
        return Err(invalid(&sha_at, "not 64 lowercase hex digits"));
    }
    let size_at = format!("{at}.size");
    let size = positive_integer(map.get("size"), &size_at)?;
    if let Some(max) = kind.max_artifact_bytes()
        && size > max
    {
        return Err(invalid(
            &size_at,
            &format!("larger than the {max} bytes a {kind} may be"),
        ));
    }
    Ok(Artifact {
        url: url.to_string(),
        sha256: sha256.to_string(),
        size,
    })
}

/// The permissions this release knows. A version asking for another (a
/// newer release's) is kept, and resolution skips it as needing a newer
/// host ([`Incompatibility::UnknownPermission`](crate::Incompatibility::UnknownPermission)).
pub(crate) const PERMISSIONS: [&str; 8] = [
    "native-code",
    "filesystem-read",
    "filesystem-write",
    "network",
    "process",
    "environment",
    "clipboard",
    "ansi-output",
];

/// The crate capability kinds this release knows (the registrar's). A crate
/// version declaring another is kept, and resolution skips it
/// ([`Incompatibility::UnknownCapability`](crate::Incompatibility::UnknownCapability)).
pub(crate) const CRATE_CAPABILITIES: [&str; 9] = [
    "highlighter",
    "code-highlighter",
    "theme",
    "box-style",
    "renderer",
    "fence-renderer",
    "transform",
    "action",
    "component",
];

fn capabilities(
    kind: Kind,
    value: Option<&Value>,
    at: &str,
) -> Result<Vec<Capability>, ListingError> {
    let at = format!("{at}.capabilities");
    let list = value
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(&at, "missing or not an array"))?;
    if list.len() > 64 {
        return Err(invalid(&at, "at most 64 capabilities"));
    }
    if list.is_empty() && matches!(kind, Kind::WasmPlugin | Kind::Theme) {
        return Err(invalid(&at, &format!("a {kind} lists at least one")));
    }
    list.iter()
        .enumerate()
        .map(|(i, item)| {
            let at = format!("{at}[{i}]");
            let map = item
                .as_object()
                .ok_or_else(|| invalid(&at, "not an object"))?;
            let ckind = string(map, "kind", &format!("{at}.kind"))?;
            let name = string(map, "name", &format!("{at}.name"))?;
            let kind_ok = match kind {
                // Kept even when unknown here (a kind a newer release
                // added): resolution skips the version.
                Kind::Crate | Kind::WasmPlugin => is_keyword(ckind),
                Kind::MicroPack => ckind == "asset",
                Kind::Theme => ckind == "theme",
                Kind::Agent => ckind == "agent",
            };
            if !kind_ok {
                return Err(invalid(
                    &format!("{at}.kind"),
                    &format!("not a {kind} capability"),
                ));
            }
            let name_ok = match kind {
                Kind::MicroPack => is_micro_name(name),
                _ => crate::util::is_valid_name(name),
            };
            if !name_ok {
                return Err(invalid(
                    &format!("{at}.name"),
                    "not a valid capability name",
                ));
            }
            Ok(Capability {
                kind: ckind.to_string(),
                name: name.to_string(),
            })
        })
        .collect()
}

fn permissions(kind: Kind, value: Option<&Value>, at: &str) -> Result<Vec<String>, ListingError> {
    let at = format!("{at}.permissions");
    let list = value
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(&at, "missing or not an array"))?;
    let mut out: Vec<String> = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let item_at = format!("{at}[{i}]");
        let name = item
            .as_str()
            .filter(|p| is_keyword(p))
            .ok_or_else(|| invalid(&item_at, "not a permission name"))?;
        if out.iter().any(|p| p == name) {
            return Err(invalid(&item_at, "listed twice"));
        }
        // A permission this release does not know (a newer release's) is
        // kept, and resolution skips the version: only a newer host can
        // tell whether it is one this kind may ask for.
        let allowed = !PERMISSIONS.contains(&name)
            || match kind {
                Kind::Crate | Kind::Agent => name != "ansi-output",
                Kind::WasmPlugin => name == "ansi-output",
                Kind::MicroPack | Kind::Theme => false,
            };
        if !allowed {
            return Err(invalid(&item_at, &format!("a {kind} cannot have {name:?}")));
        }
        out.push(name.to_string());
    }
    if matches!(kind, Kind::Crate | Kind::Agent) && !out.iter().any(|p| p == "native-code") {
        return Err(invalid(&at, &format!("a {kind} always has 'native-code'")));
    }
    Ok(out)
}

fn version(
    schema: u64,
    kind: Kind,
    value: &Value,
    at: &str,
) -> Result<ListedVersion, ListingError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid(at, "not an object"))?;
    let version_at = format!("{at}.version");
    let text = string(map, "version", &version_at)?;
    if text.len() > 256 {
        return Err(invalid(&version_at, "longer than 256 bytes"));
    }
    let number = Version::parse(text).map_err(|e| invalid(&version_at, &e.to_string()))?;
    let published_at = format!("{at}.published");
    let published = string(map, "published", &published_at)?;
    if parse_date(published).is_none() {
        return Err(invalid(&published_at, "not a real day YYYY-MM-DD"));
    }
    let source_revision = match map.get("source_revision") {
        None => None,
        Some(Value::String(rev)) if is_lower_hex(rev, 40) || is_lower_hex(rev, 64) => {
            Some(rev.clone())
        }
        Some(_) => {
            return Err(invalid(
                &format!("{at}.source_revision"),
                "not a full Git commit (40 or 64 lowercase hex digits)",
            ));
        }
    };
    if kind == Kind::WasmPlugin && source_revision.is_none() {
        return Err(invalid(
            &format!("{at}.source_revision"),
            "required for a WASM plugin",
        ));
    }
    let yanked = match (map.get("yanked"), map.get("yank_reason")) {
        (Some(Value::Bool(true)), Some(Value::String(reason))) => {
            Some(line(reason, &format!("{at}.yank_reason"))?.to_string())
        }
        (Some(Value::Bool(true)), _) => {
            return Err(invalid(
                &format!("{at}.yank_reason"),
                "required when yanked",
            ));
        }
        (Some(Value::Bool(false)) | None, None) => None,
        (Some(Value::Bool(false)) | None, Some(_)) => {
            return Err(invalid(
                &format!("{at}.yank_reason"),
                "only for a yanked version",
            ));
        }
        (Some(_), _) => return Err(invalid(&format!("{at}.yanked"), "not a boolean")),
    };
    Ok(ListedVersion {
        version: number,
        published: published.to_string(),
        requires: requires(schema, kind, map.get("requires"), at)?,
        artifact: artifact(kind, map.get("artifact"), at)?,
        source_revision,
        capabilities: capabilities(kind, map.get("capabilities"), at)?,
        permissions: permissions(kind, map.get("permissions"), at)?,
        yanked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn examples(which: &str) -> Vec<PathBuf> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/marketplace/examples")
            .join(which);
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        files
    }

    #[test]
    fn a_line_refuses_c0_del_and_c1_controls() {
        assert_eq!(line("plain text é", "x").unwrap(), "plain text é");
        for control in ['\u{1b}', '\u{7f}', '\u{85}', '\u{9b}', '\u{9f}'] {
            let text = format!("a{control}b");
            assert!(line(&text, "x").is_err(), "{control:?} was accepted");
        }
    }

    #[test]
    fn the_valid_examples_parse() {
        let files = examples("valid");
        assert!(files.len() >= 4);
        for path in files {
            let bytes = std::fs::read(&path).unwrap();
            if let Err(e) = Listing::parse_unverified(&bytes) {
                panic!("{}: {e}", path.display());
            }
        }
    }

    #[test]
    fn the_invalid_examples_are_refused() {
        let files = examples("invalid");
        assert!(files.len() >= 13);
        for path in files {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                Listing::parse_unverified(&bytes).is_err(),
                "{} was accepted",
                path.display()
            );
        }
    }

    #[test]
    fn the_shout_example_reads_as_written() {
        let path = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("shout.json"))
            .unwrap();
        let listing = Listing::parse_unverified(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(listing.kind, Kind::WasmPlugin);
        assert_eq!(listing.tier, Tier::Community);
        let newest = &listing.versions[0];
        assert_eq!(newest.requires, Requires::Abi { major: 1, minor: 0 });
        assert!(!newest.is_yanked());
        assert!(listing.versions.iter().any(ListedVersion::is_yanked));
    }

    #[test]
    fn recommended_reads_as_written() {
        let path = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("status-icons.json"))
            .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let listing = Listing::parse_unverified(text.as_bytes()).unwrap();
        let recommended = listing.recommended.unwrap();
        assert_eq!(recommended.since, "2026-10-26");
        assert!(recommended.note.starts_with("Clear status badges"));
        let long = text.replacen(&recommended.note, &"x".repeat(MAX_RECOMMENDED_NOTE + 1), 1);
        assert!(Listing::parse_unverified(long.as_bytes()).is_err());
        let bad_day = text.replacen("\"since\": \"2026-10-26\"", "\"since\": \"2026-02-30\"", 1);
        assert!(Listing::parse_unverified(bad_day.as_bytes()).is_err());
        let without = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("shout.json"))
            .unwrap();
        let listing = Listing::parse_unverified(&std::fs::read(without).unwrap()).unwrap();
        assert_eq!(listing.recommended, None);
    }

    #[test]
    fn an_agent_listing_reads_its_launch_command() {
        let path = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("echo-agent.json"))
            .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let listing = Listing::parse_unverified(text.as_bytes()).unwrap();
        assert_eq!(listing.kind, Kind::Agent);
        assert!(!listing.kind.is_installable());
        let agent = listing.agent.as_ref().unwrap();
        assert_eq!(agent.argv(), ["echo-agent", "--acp"]);
        assert_eq!(agent.env, ["ECHO_AGENT_API_KEY"]);
        assert_eq!(agent.install, "npm install -g @example/echo-agent");
        assert_eq!(listing.versions[0].requires, Requires::Acp(1));
        let host = crate::Host::new(semver::Version::new(0, 1, 0), (1, 0), ["transform"]);
        assert!(host.check(listing.kind, &listing.versions[0]).is_ok());
        let newer = text.replace("\"acp\": 1", "\"acp\": 2");
        let newer = Listing::parse_unverified(newer.as_bytes()).unwrap();
        assert_eq!(
            host.check(newer.kind, &newer.versions[0]),
            Err(crate::Incompatibility::Acp {
                required: 2,
                host: 1
            })
        );
        // The rules the schema states, refused here too.
        for (from, to, at) in [
            (
                "\"command\": \"echo-agent\"",
                "\"command\": \"bin/echo-agent\"",
                "agent.command",
            ),
            (
                "\"command\": \"echo-agent\"",
                "\"command\": \"echo-agent --acp\"",
                "agent.command",
            ),
            ("\"ECHO_AGENT_API_KEY\"", "\"lower_case\"", "agent.env[0]"),
            (
                "\"install\": \"npm install -g @example/echo-agent\"",
                "\"install\": \"\"",
                "agent.install",
            ),
            ("\"acp\": 1", "\"theme_format\": 1", "versions[0].requires"),
            ("\"native-code\",", "", "versions[0].permissions"),
            ("\"kind\": \"agent\",", "\"kind\": \"crate\",", "crate"),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            match Listing::parse_unverified(changed.as_bytes()) {
                Err(ListingError::Invalid { at: got, .. }) => assert_eq!(got, at, "{to}"),
                other => panic!("{to}: {other:?}"),
            }
        }
        let doubled = text.replacen(
            "\"ECHO_AGENT_API_KEY\"",
            "\"ECHO_AGENT_API_KEY\", \"ECHO_AGENT_API_KEY\"",
            1,
        );
        assert!(Listing::parse_unverified(doubled.as_bytes()).is_err());
        let without = text.replacen("\"agent\": {", "\"agent_gone\": {", 1);
        assert!(matches!(
            Listing::parse_unverified(without.as_bytes()),
            Err(ListingError::Invalid { at, .. }) if at == "agent"
        ));
    }

    #[test]
    fn unknown_keys_are_ignored_but_unknown_schema_versions_are_not() {
        let path = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("solarized.json"))
            .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let extra = text.replacen('{', "{\"future_key\": true,", 1);
        assert!(Listing::parse_unverified(extra.as_bytes()).is_ok());
        // Schema 2 changes only a crate's requirement, so a theme reads the same.
        let v2 = text.replacen("\"schema_version\": 1", "\"schema_version\": 2", 1);
        assert!(Listing::parse_unverified(v2.as_bytes()).is_ok());
        let v3 = text.replacen("\"schema_version\": 1", "\"schema_version\": 3", 1);
        assert!(matches!(
            Listing::parse_unverified(v3.as_bytes()),
            Err(ListingError::UnsupportedSchema(3))
        ));
    }

    #[test]
    fn values_a_newer_release_adds_skip_the_version_not_the_listing() {
        let path = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("lumis.json"))
            .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let host = crate::Host::new(Version::new(0, 1, 0), (1, 0), ["transform"]);
        let newest = |text: &str| {
            let listing = Listing::parse_unverified(text.as_bytes()).unwrap();
            host.check(listing.kind, &listing.versions[0])
        };
        assert_eq!(newest(&text), Ok(()));
        // A permission this release does not know: the listing reads, and
        // the version needs a newer host.
        let camera = text.replacen("\"native-code\"", "\"native-code\", \"camera\"", 1);
        let reason = newest(&camera).unwrap_err();
        assert_eq!(
            reason,
            crate::Incompatibility::UnknownPermission {
                permission: "camera".into()
            }
        );
        assert!(reason.needs_newer_host());
        // A crate capability kind it does not know: the same.
        let widget = text.replacen("\"code-highlighter\"", "\"widget\"", 1);
        let reason = newest(&widget).unwrap_err();
        assert_eq!(
            reason,
            crate::Incompatibility::UnknownCapability {
                kind: "widget".into()
            }
        );
        assert!(reason.needs_newer_host());
        // Still a name, though, and a known permission still keeps its
        // kind's rules; a tier stays closed.
        for (from, to) in [
            ("\"native-code\"", "\"native-code\", \"Camera!\""),
            ("\"code-highlighter\"", "\"Widget\""),
            ("\"native-code\"", "\"native-code\", \"ansi-output\""),
            ("\"tier\": \"official\"", "\"tier\": \"gold\""),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            assert!(
                Listing::parse_unverified(changed.as_bytes()).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn a_crates_plugin_api_is_a_version_requirement() {
        let path = examples("valid")
            .into_iter()
            .find(|p| p.ends_with("lumis.json"))
            .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let requirement = |listing: &Listing| match &listing.versions[0].requires {
            Requires::PluginApi(req) => req.to_string(),
            other => panic!("{other:?}"),
        };
        // Schema 2 states the requirement.
        let listing = Listing::parse_unverified(text.as_bytes()).unwrap();
        assert_eq!(listing.schema_version, 2);
        assert_eq!(requirement(&listing), "^0.1");
        // Schema 1's integers read as the crate versions they stood for.
        for (number, expected) in [(1, "^0.0"), (2, "^0.1"), (3, "^1"), (4, "^2")] {
            let v1 = text
                .replacen("\"schema_version\": 2", "\"schema_version\": 1", 1)
                .replacen(
                    "\"plugin_api\": \"^0.1\"",
                    &format!("\"plugin_api\": {number}"),
                    1,
                )
                .replacen("\"plugin_api\": \"^0.0\"", "\"plugin_api\": 1", 1);
            let listing = Listing::parse_unverified(v1.as_bytes()).unwrap();
            assert_eq!(requirement(&listing), expected, "{number}");
        }
        // Each schema has its own spelling, and an empty requirement says nothing.
        for (from, to) in [
            ("\"schema_version\": 2", "\"schema_version\": 1"),
            ("\"plugin_api\": \"^0.1\"", "\"plugin_api\": 2"),
            ("\"plugin_api\": \"^0.1\"", "\"plugin_api\": \"*\""),
            ("\"plugin_api\": \"^0.1\"", "\"plugin_api\": \"0.1 and up\""),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            assert!(
                matches!(Listing::parse_unverified(changed.as_bytes()), Err(ListingError::Invalid { ref at, .. }) if at.ends_with("requires.plugin_api")),
                "{to}"
            );
        }
    }
}
