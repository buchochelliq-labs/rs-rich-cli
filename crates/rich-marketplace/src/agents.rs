//! The agents taken from the marketplace: `agents.json` in the install
//! directory, beside the lockfile.
//!
//! An `agent` listing is never installed: nothing is downloaded and no
//! installer runs. "Installing" one records its verified launch command
//! here, with its install hint for the user to follow; an ACP client
//! (Cornacai) reads the file to offer the agents whose program is on
//! `PATH`. The file holds only what came from a listing whose signature
//! and hash were checked: a client starts the command as written, so it
//! is written by [`AgentList::add`] from a [`VerifiedVersion`] and nothing
//! else, and an entry read back is checked with the listing's rules again.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::error::AgentsError;
use crate::index::VerifiedVersion;
use crate::listing::{Kind, Tier, is_env_name, is_program_name, line};
use crate::util::{is_valid_name, parse_json};

/// The file's name in the install directory.
pub const AGENTS_FILE_NAME: &str = "agents.json";

/// The format this release writes and reads.
pub const AGENTS_SCHEMA_VERSION: u64 = 1;

/// An agent recorded from its listing. Only [`AgentList::add`] makes one
/// from a listing, and [`AgentList::load`] reads one back only when it
/// keeps the listing's rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedAgent {
    id: String,
    name: String,
    description: String,
    tier: Tier,
    version: semver::Version,
    command: String,
    args: Vec<String>,
    env: Vec<String>,
    install: String,
    homepage: String,
}

impl ListedAgent {
    /// The listing's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Its name, for people.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// One line on it.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The listing's tier.
    pub fn tier(&self) -> Tier {
        self.tier
    }

    /// The listed version recorded.
    pub fn version(&self) -> &semver::Version {
        &self.version
    }

    /// The program, a bare name looked for on `PATH`.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// Its arguments.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// The environment variables it reads (names only).
    pub fn env(&self) -> &[String] {
        &self.env
    }

    /// How to install the program.
    pub fn install(&self) -> &str {
        &self.install
    }

    /// Its homepage, else its repository.
    pub fn homepage(&self) -> &str {
        &self.homepage
    }

    /// The launch command: the program, then its arguments.
    pub fn argv(&self) -> Vec<String> {
        std::iter::once(self.command.clone())
            .chain(self.args.iter().cloned())
            .collect()
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "description": self.description,
            "tier": self.tier.as_str(),
            "version": self.version.to_string(),
            "command": self.command,
            "args": self.args,
            "env": self.env,
            "install": self.install,
            "homepage": self.homepage,
        })
    }

    /// An entry read back, checked with the rules its listing was: a valid
    /// id, one-line text, a SemVer version, a bare program name, one-line
    /// arguments and environment names of `A-Z`, `0-9` and `_`.
    fn from_json(value: &Value) -> Option<ListedAgent> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let one_line = |key: &str| text(key).filter(|t| line(t, key).is_ok());
        let optional_line = |key: &str| match value.get(key) {
            None => Some(String::new()),
            Some(_) => text(key).filter(|t| t.is_empty() || line(t, key).is_ok()),
        };
        let list = |key: &str, ok: fn(&str) -> bool| -> Option<Vec<String>> {
            match value.get(key) {
                None => Some(Vec::new()),
                Some(Value::Array(items)) if items.len() <= 32 => items
                    .iter()
                    .map(|item| item.as_str().filter(|t| ok(t)).map(str::to_owned))
                    .collect(),
                Some(_) => None,
            }
        };
        let version = semver::Version::parse(&text("version")?).ok()?;
        Some(ListedAgent {
            id: text("id").filter(|id| is_valid_name(id))?,
            name: one_line("name")?,
            description: optional_line("description")?,
            tier: Tier::parse(&text("tier")?)?,
            version,
            command: text("command").filter(|c| is_program_name(c))?,
            args: list("args", |a| line(a, "").is_ok())?,
            env: list("env", is_env_name)?,
            install: optional_line("install")?,
            homepage: optional_line("homepage")?,
        })
    }
}

/// The agents recorded in an install directory, in the order added.
///
/// ```
/// # let read = |name: &str| {
/// #     std::fs::read(format!("{}/tests/formats/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
/// # };
/// use rich_marketplace::AgentList;
///
/// let text = read("agents.json");
/// let agents = AgentList::parse(&text)?;
/// let echo = agents.get("echo-agent").unwrap();
/// assert_eq!(echo.argv(), ["echo-agent", "--acp"]);
/// assert_eq!(echo.env(), ["ECHO_AGENT_API_KEY"]);
/// assert!(agents.skipped().is_empty());
/// assert_eq!(agents.to_json().as_bytes(), text);
/// # Ok::<(), rich_marketplace::AgentsError>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentList {
    agents: Vec<ListedAgent>,
    skipped: Vec<String>,
}

impl AgentList {
    /// An empty list.
    pub fn new() -> AgentList {
        AgentList::default()
    }

    /// The file in `dir`.
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(AGENTS_FILE_NAME)
    }

    /// Reads `dir`'s list; a missing file is an empty list. A file of
    /// another format, or one that is not JSON, is refused. An entry that
    /// breaks its listing's rules (a program given as a path, say) is left
    /// out and named in [`skipped`](Self::skipped), for the caller to say
    /// so.
    pub fn load(dir: &Path) -> Result<AgentList, AgentsError> {
        let path = AgentList::path(dir);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(AgentList::new()),
            Err(e) => {
                return Err(AgentsError::Io {
                    path,
                    source: Arc::new(e),
                });
            }
        };
        AgentList::parse(&bytes)
    }

    /// Reads an `agents.json` document, as [`load`](Self::load) does.
    pub fn parse(bytes: &[u8]) -> Result<AgentList, AgentsError> {
        let value =
            parse_json(bytes).map_err(|e| AgentsError::Invalid(format!("not JSON: {e}")))?;
        match value.get("schema_version").and_then(Value::as_u64) {
            Some(AGENTS_SCHEMA_VERSION) => {}
            Some(other) => return Err(AgentsError::UnsupportedSchema(other)),
            None => {
                return Err(AgentsError::Invalid(
                    "schema_version: missing or not an integer".into(),
                ));
            }
        }
        let mut list = AgentList::new();
        let entries = match value.get("agents") {
            None => &[][..],
            Some(Value::Array(items)) => &items[..],
            Some(_) => return Err(AgentsError::Invalid("agents: not an array".into())),
        };
        for (i, entry) in entries.iter().enumerate() {
            match ListedAgent::from_json(entry) {
                Some(agent) if list.get(&agent.id).is_none() => list.agents.push(agent),
                _ => list.skipped.push(
                    entry
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|id| is_valid_name(id))
                        .map_or_else(|| format!("agents[{i}]"), str::to_string),
                ),
            }
        }
        Ok(list)
    }

    /// The entries [`load`](Self::load) left out for breaking their
    /// listing's rules: each one's id, or `agents[N]` when it has no valid
    /// id. They are not written back by [`save`](Self::save).
    pub fn skipped(&self) -> &[String] {
        &self.skipped
    }

    /// The list as `agents.json`'s text.
    pub fn to_json(&self) -> String {
        let value = json!({
            "schema_version": AGENTS_SCHEMA_VERSION,
            "agents": self.agents.iter().map(ListedAgent::to_json).collect::<Vec<_>>(),
        });
        let mut text = serde_json::to_string_pretty(&value).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Writes the list to `dir` (written aside, then renamed).
    pub fn save(&self, dir: &Path) -> Result<(), AgentsError> {
        let path = AgentList::path(dir);
        let io = |source: io::Error| AgentsError::Io {
            path: path.clone(),
            source: Arc::new(source),
        };
        crate::lockfile::create_private_dir_all(dir).map_err(io)?;
        crate::lockfile::write_atomically(&path, self.to_json().as_bytes()).map_err(io)
    }

    /// Every agent recorded.
    pub fn agents(&self) -> &[ListedAgent] {
        &self.agents
    }

    /// The agent `id`, if recorded.
    pub fn get(&self, id: &str) -> Option<&ListedAgent> {
        self.agents.iter().find(|a| a.id == id)
    }

    /// Records `version` of an agent's listing, read through a verified
    /// index, replacing an earlier record of it. `None` when the listing
    /// is not an agent's.
    pub fn add(&mut self, version: VerifiedVersion<'_>) -> Option<&ListedAgent> {
        let listing = version.listing();
        if listing.kind() != Kind::Agent {
            return None;
        }
        let info = listing.agent()?;
        let agent = ListedAgent {
            id: listing.id().to_string(),
            name: listing.name().to_string(),
            description: listing.description().to_string(),
            tier: listing.tier(),
            version: version.version().clone(),
            command: info.command().to_string(),
            args: info.args().to_vec(),
            env: info.env().to_vec(),
            install: info.install().to_string(),
            homepage: listing
                .homepage()
                .unwrap_or_else(|| listing.repository())
                .to_string(),
        };
        match self.agents.iter().position(|a| a.id == agent.id) {
            Some(at) => {
                self.agents[at] = agent;
                self.agents.get(at)
            }
            None => {
                self.agents.push(agent);
                self.agents.last()
            }
        }
    }

    /// Forgets the agent `id`; whether it was recorded.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.agents.len();
        self.agents.retain(|a| a.id != id);
        self.agents.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{VerifiedIndex, VerifiedListing};
    use crate::listing::Listing;

    fn example(name: &str) -> VerifiedListing {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/marketplace/examples/valid")
            .join(name);
        let listing = Listing::parse_unverified(&std::fs::read(path).unwrap()).unwrap();
        let index = VerifiedIndex::for_tests(1, [listing.id()]);
        VerifiedListing::for_tests(listing, &index)
    }

    fn newest(listing: &VerifiedListing) -> VerifiedVersion<'_> {
        listing.verified_versions().next().unwrap()
    }

    #[test]
    fn an_agent_is_recorded_saved_read_back_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("marketplace-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(AgentList::load(&dir).unwrap().agents().is_empty());
        let listing = example("echo-agent.json");
        let mut list = AgentList::new();
        let added = list.add(newest(&listing)).unwrap();
        assert_eq!(added.argv(), ["echo-agent", "--acp"]);
        assert_eq!(added.homepage(), "https://example.com/echo-agent");
        assert_eq!(added.version().to_string(), "1.4.0");
        // Added again: replaced, not doubled.
        list.add(newest(&listing)).unwrap();
        assert_eq!(list.agents().len(), 1);
        // Only an agent's listing is recorded.
        let theme = example("solarized.json");
        assert!(list.add(newest(&theme)).is_none());
        list.save(&dir).unwrap();
        let read = AgentList::load(&dir).unwrap();
        assert_eq!(read, list);
        assert_eq!(read.get("echo-agent").unwrap().tier(), Tier::Community);
        let mut read = read;
        assert!(read.remove("echo-agent"));
        assert!(!read.remove("echo-agent"));
        read.save(&dir).unwrap();
        assert!(AgentList::load(&dir).unwrap().agents().is_empty());
        // Another format is refused, not read as empty.
        std::fs::write(AgentList::path(&dir), "{\"schema_version\": 2}").unwrap();
        assert!(matches!(
            AgentList::load(&dir),
            Err(AgentsError::UnsupportedSchema(2))
        ));
        std::fs::write(AgentList::path(&dir), "not json").unwrap();
        assert!(matches!(
            AgentList::load(&dir),
            Err(AgentsError::Invalid(_))
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An entry is read back with the rules it was written with: what
    /// breaks them is left out and named, never started.
    #[test]
    fn entries_read_back_keep_the_listings_rules() {
        let good = r#"{"id": "echo-agent", "name": "Echo", "tier": "community", "version": "1.4.0",
            "command": "echo-agent", "args": ["--acp"], "env": ["ECHO_KEY"]}"#;
        let parse = |entries: &[String]| {
            AgentList::parse(
                format!(
                    "{{\"schema_version\": 1, \"agents\": [{}]}}",
                    entries.join(",")
                )
                .as_bytes(),
            )
            .unwrap()
        };
        let list = parse(&[good.to_string()]);
        assert_eq!(list.agents().len(), 1);
        assert!(list.skipped().is_empty());
        for (from, to) in [
            (
                "\"command\": \"echo-agent\"",
                "\"command\": \"/tmp/echo-agent\"",
            ),
            (
                "\"command\": \"echo-agent\"",
                "\"command\": \"echo-agent --acp\"",
            ),
            ("\"command\": \"echo-agent\"", "\"command\": \"\""),
            ("\"ECHO_KEY\"", "\"lower_case\""),
            ("\"ECHO_KEY\"", "\"LD_PRELOAD=/x\""),
            ("\"--acp\"", "\"two\\nlines\""),
            ("\"Echo\"", "\"Echo\\u001b[2J\""),
            ("\"1.4.0\"", "\"latest\""),
            ("\"echo-agent\", \"name\"", "\"../echo\", \"name\""),
            ("\"community\"", "\"trusted\""),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            let list = parse(&[bad.clone(), good.replace("echo-agent", "other")]);
            assert_eq!(list.agents().len(), 1, "{bad}");
            assert_eq!(list.agents()[0].id(), "other", "{bad}");
            assert_eq!(list.skipped().len(), 1, "{bad}");
        }
        // Named by its id when it has a valid one, else by its place.
        let list = parse(&[
            good.replace("echo-agent\", \"name", "echo\", \"name")
                .replace("\"--acp\"", "1"),
            "{}".into(),
        ]);
        assert_eq!(list.skipped(), ["echo", "agents[1]"]);
        // The same id twice: the first is kept.
        let list = parse(&[good.to_string(), good.to_string()]);
        assert_eq!(list.agents().len(), 1);
        assert_eq!(list.skipped(), ["echo-agent"]);
    }
}
