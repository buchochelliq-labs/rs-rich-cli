//! The configuration file, `cornacai/config.toml` in the user's config
//! directory, and the agents Cornacai knows how to start: built in, and
//! recorded from the marketplace's `agent` listings (`rich plugin install
//! ID`). The format is [`docs/formats/cornacai-config.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/cornacai-config/):
//!
//! ```toml
//! # The agent's launch command: the program and its arguments (a string
//! # is split on whitespace), or a marketplace listing, resolved on each
//! # start: agent = { listing = "gemini" }
//! agent = ["claude-agent-acp"]
//! # The shell pane's command (default: $SHELL, else sh).
//! shell = ["bash", "-l"]
//!
//! # What the agent may ask the client to do. Writes are always shown as
//! # a diff to accept or reject; each terminal command is asked about.
//! [capabilities]
//! read = true
//! write = true
//! terminal = true
//!
//! # The agent's commands on a PTY (colour, programs that want a
//! # terminal) instead of pipes; pipes when a PTY cannot be opened.
//! [terminal]
//! pty = true
//!
//! # Keep each conversation, and the prompts typed, on disk beside the
//! # session file (off by default: nothing of a conversation is written).
//! [sessions]
//! keep_conversations = true
//!
//! # Seconds after Esc asks the agent to cancel a turn before Cornacai
//! # says it has not stopped and offers to restart it (Ctrl+R). The turn
//! # stays open until the agent ends it.
//! [turn]
//! cancel_grace = 10
//!
//! # The look: a theme by name (auto, tide-dark, tide-light, or one of
//! # intuiTUIve's palette themes such as nord), and a stylesheet over it
//! # (a path, from this file's directory when it is relative).
//! [look]
//! theme = "tide-light"
//! stylesheet = "cornacai.css"
//! ```
//!
//! An unknown key is ignored with a warning in the first tab (a louder one
//! inside `[capabilities]`, where a misspelling leaves a capability on); a
//! known key whose value does not read is an error.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rich_marketplace::{AgentList, InstallDir, ListedAgent};

/// Why the configuration did not read, or could not be saved.
#[derive(Debug)]
#[non_exhaustive]
pub(crate) enum ConfigError {
    /// The file is there but could not be read or written.
    Read {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// It is not TOML.
    Parse {
        /// The file, when read from one.
        path: Option<PathBuf>,
        /// The line the parser stopped at, from 1.
        line: Option<usize>,
        /// The parser's words.
        message: String,
    },
    /// A known key whose value does not read.
    Invalid {
        /// The file, when read from one.
        path: Option<PathBuf>,
        /// The key, dotted (`capabilities.read`).
        key: String,
        /// What it takes.
        expected: String,
    },
}

impl ConfigError {
    fn invalid(key: &str, expected: &str) -> ConfigError {
        ConfigError::Invalid {
            path: None,
            key: key.to_string(),
            expected: expected.to_string(),
        }
    }

    /// The same error, read from `file`.
    fn in_file(self, file: &Path) -> ConfigError {
        match self {
            ConfigError::Parse { line, message, .. } => ConfigError::Parse {
                path: Some(file.to_path_buf()),
                line,
                message,
            },
            ConfigError::Invalid { key, expected, .. } => ConfigError::Invalid {
                path: Some(file.to_path_buf()),
                key,
                expected,
            },
            other => other,
        }
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let place = |path: &Option<PathBuf>| match path {
            Some(path) => format!("{}: ", path.display()),
            None => String::new(),
        };
        match self {
            ConfigError::Read { path, source } => write!(f, "{}: {source}", path.display()),
            ConfigError::Parse {
                path,
                line: Some(line),
                message,
            } => write!(f, "{}line {line}: {message}", place(path)),
            ConfigError::Parse { path, message, .. } => write!(f, "{}{message}", place(path)),
            ConfigError::Invalid {
                path,
                key,
                expected,
            } => write!(f, "{}`{key}`: {expected}", place(path)),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Read { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// The agent the configuration names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentSetting {
    /// A launch command: the program and its arguments.
    Command(Vec<String>),
    /// A marketplace listing's id, resolved through `agents.json` on each
    /// start.
    Listing(String),
}

/// A warning about the configuration: plain text, and whether it is loud
/// (a key that may have meant to turn a capability off).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Warning {
    pub text: String,
    pub loud: bool,
}

/// The settings the app runs with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    /// The agent, if one was chosen.
    pub agent: Option<AgentSetting>,
    /// The shell pane's command.
    pub shell: Option<Vec<String>>,
    /// Offer `fs/read_text_file`.
    pub read: bool,
    /// Offer `fs/write_text_file` (each write reviewed as a diff).
    pub write: bool,
    /// Offer `terminal/*` (each command asked about).
    pub terminal: bool,
    /// Run the agent's commands on a PTY.
    pub pty: bool,
    /// Whether conversations and the prompt's history are kept on disk
    /// (`sessions.keep_conversations`); off by default.
    pub keep_conversations: bool,
    /// How long after a cancel the agent is said not to have stopped.
    pub cancel_grace: std::time::Duration,
    /// The theme's name (`look.theme`), one `Theme::chosen` knows; `None`
    /// is the default look.
    pub theme: Option<String>,
    /// The user's stylesheet (`look.stylesheet`), as written.
    pub stylesheet: Option<PathBuf>,
    warnings: Vec<Warning>,
}

impl Default for Config {
    /// No agent, the default shell, and every capability on: reads
    /// answered, writes and terminals asking.
    fn default() -> Config {
        Config {
            agent: None,
            shell: None,
            read: true,
            write: true,
            terminal: true,
            pty: false,
            keep_conversations: false,
            cancel_grace: crate::app::CANCEL_GRACE,
            theme: None,
            stylesheet: None,
            warnings: Vec::new(),
        }
    }
}

/// The keys each table knows.
const TOP_KEYS: &[&str] = &[
    "agent",
    "shell",
    "capabilities",
    "terminal",
    "sessions",
    "turn",
    "look",
];

/// What a theme's name may be, for an error: the first names, and where
/// the rest are.
pub(crate) fn theme_names() -> String {
    "a theme's name: auto, tide-dark, tide-light, dark, light, mono, or a palette theme \
     (textual-dark, nord, gruvbox, dracula, tokyo-night, …)"
        .to_string()
}

/// A stylesheet's path as the user wrote it: `~/` is the home directory,
/// and a relative path starts at `base` (the configuration's directory
/// for the file's key, the current one for the flag).
pub(crate) fn sheet_path(written: &Path, base: Option<&Path>) -> PathBuf {
    if let Ok(rest) = written.strip_prefix("~")
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    match base {
        Some(base) => base.join(written),
        None => written.to_path_buf(),
    }
}

impl Config {
    /// Reads a configuration: unknown keys warn ([`Config::warnings`]), a
    /// known key whose value does not read is an error.
    pub(crate) fn parse(text: &str) -> Result<Config, ConfigError> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| {
            let line = e
                .span()
                .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
            ConfigError::Parse {
                path: None,
                line,
                message: e.message().trim().to_string(),
            }
        })?;
        let mut config = Config::default();
        let words = |key: &str, value: &toml::Value| -> Result<Vec<String>, ConfigError> {
            match value {
                toml::Value::String(line) => {
                    Ok(line.split_whitespace().map(str::to_owned).collect())
                }
                toml::Value::Array(items) => items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| ConfigError::invalid(key, "every argument is a string"))
                    })
                    .collect(),
                _ => Err(ConfigError::invalid(
                    key,
                    "a command, as a list or a string",
                )),
            }
        };
        for key in table.keys() {
            if !TOP_KEYS.contains(&key.as_str()) {
                config.warn(format!("unknown key `{key}`: ignored"), false);
            }
        }
        if let Some(agent) = table.get("agent") {
            config.agent = match agent {
                toml::Value::Table(listed) => {
                    for key in listed.keys().filter(|k| *k != "listing") {
                        config.warn(format!("unknown key `agent.{key}`: ignored"), false);
                    }
                    let id = listed
                        .get("listing")
                        .and_then(toml::Value::as_str)
                        .filter(|id| !id.trim().is_empty())
                        .ok_or_else(|| {
                            ConfigError::invalid("agent.listing", "a marketplace listing's id")
                        })?;
                    Some(AgentSetting::Listing(id.to_string()))
                }
                other => Some(words("agent", other)?)
                    .filter(|a| !a.is_empty())
                    .map(AgentSetting::Command),
            };
        }
        if let Some(shell) = table.get("shell") {
            config.shell = Some(words("shell", shell)?).filter(|s| !s.is_empty());
        }
        let section = |name: &str| -> Result<Option<&toml::Table>, ConfigError> {
            match table.get(name) {
                None => Ok(None),
                Some(toml::Value::Table(t)) => Ok(Some(t)),
                Some(_) => Err(ConfigError::invalid(name, "a table")),
            }
        };
        if let Some(caps) = section("capabilities")? {
            for key in caps.keys() {
                if !["read", "write", "terminal"].contains(&key.as_str()) {
                    config.warn(
                        format!(
                            "unknown key `capabilities.{key}`: ignored, so what it may have                              meant to turn off stays on (the keys are read, write and terminal)"
                        ),
                        true,
                    );
                }
            }
            for (key, slot) in [
                ("read", &mut config.read),
                ("write", &mut config.write),
                ("terminal", &mut config.terminal),
            ] {
                if let Some(value) = caps.get(key) {
                    *slot = value.as_bool().ok_or_else(|| {
                        ConfigError::invalid(&format!("capabilities.{key}"), "true or false")
                    })?;
                }
            }
        }
        if let Some(terminal) = section("terminal")? {
            for key in terminal.keys().filter(|k| *k != "pty") {
                config.warn(format!("unknown key `terminal.{key}`: ignored"), false);
            }
            if let Some(value) = terminal.get("pty") {
                config.pty = value
                    .as_bool()
                    .ok_or_else(|| ConfigError::invalid("terminal.pty", "true or false"))?;
            }
        }
        if let Some(sessions) = section("sessions")? {
            for key in sessions.keys().filter(|k| *k != "keep_conversations") {
                config.warn(format!("unknown key `sessions.{key}`: ignored"), false);
            }
            if let Some(value) = sessions.get("keep_conversations") {
                config.keep_conversations = value.as_bool().ok_or_else(|| {
                    ConfigError::invalid("sessions.keep_conversations", "true or false")
                })?;
            }
        }
        if let Some(turn) = section("turn")? {
            for key in turn.keys().filter(|k| *k != "cancel_grace") {
                config.warn(format!("unknown key `turn.{key}`: ignored"), false);
            }
            if let Some(value) = turn.get("cancel_grace") {
                let seconds = match value {
                    toml::Value::Integer(n) => *n as f64,
                    toml::Value::Float(f) => *f,
                    _ => f64::NAN,
                };
                if !(seconds.is_finite() && seconds > 0.0 && seconds <= 3600.0) {
                    return Err(ConfigError::invalid(
                        "turn.cancel_grace",
                        "seconds, more than 0 and at most 3600",
                    ));
                }
                config.cancel_grace = std::time::Duration::from_secs_f64(seconds);
            }
        }
        if let Some(look) = section("look")? {
            for key in look
                .keys()
                .filter(|k| !["theme", "stylesheet"].contains(&k.as_str()))
            {
                config.warn(format!("unknown key `look.{key}`: ignored"), false);
            }
            if let Some(value) = look.get("theme") {
                let name = value
                    .as_str()
                    .filter(|name| rich_intuituive::Theme::chosen(name).is_some())
                    .ok_or_else(|| ConfigError::invalid("look.theme", &theme_names()))?;
                config.theme = Some(name.trim().to_string());
            }
            if let Some(value) = look.get("stylesheet") {
                let path = value
                    .as_str()
                    .filter(|path| !path.trim().is_empty())
                    .ok_or_else(|| ConfigError::invalid("look.stylesheet", "a file's path"))?;
                config.stylesheet = Some(PathBuf::from(path));
            }
        }
        Ok(config)
    }

    fn warn(&mut self, text: String, loud: bool) {
        self.warnings.push(Warning { text, loud });
    }

    /// What did not read but was not an error: unknown keys.
    pub(crate) fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// Reads the file at `path`; a missing file is the default.
    pub(crate) fn load(path: &Path) -> Result<Config, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text).map_err(|e| e.in_file(path)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(source) => Err(ConfigError::Read {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Saves `agent` as the agent in the file at `path`, editing the TOML
    /// where it stands: comments, layout and the other keys stay. A file
    /// that is not TOML is left alone, and the error says what to add.
    pub(crate) fn save_agent(path: &Path, agent: &AgentSetting) -> Result<(), ConfigError> {
        let old = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let value = agent_value(agent);
        let mut doc: toml_edit::DocumentMut = old.parse().map_err(|_| ConfigError::Parse {
            path: Some(path.to_path_buf()),
            line: None,
            message: format!(
                "not saved, as the file does not read as TOML: put `agent = {value}` at its top"
            ),
        })?;
        let item = toml_edit::value(value);
        match doc.get_mut("agent") {
            Some(slot) => *slot = item,
            None => {
                doc.insert("agent", item);
            }
        }
        let fail = |source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        std::fs::write(path, doc.to_string()).map_err(fail)
    }
}

/// `agent` as the configuration writes it: a list of strings, or an
/// inline table naming a listing.
fn agent_value(agent: &AgentSetting) -> toml_edit::Value {
    match agent {
        AgentSetting::Command(argv) => {
            toml_edit::Value::Array(argv.iter().map(String::as_str).collect())
        }
        AgentSetting::Listing(id) => {
            let mut table = toml_edit::InlineTable::new();
            table.insert("listing", id.as_str().into());
            toml_edit::Value::InlineTable(table)
        }
    }
}

/// The user's directory for `kind` files: `xdg` when it is absolute (the
/// XDG specification ignores a relative one), else the system's.
fn base_dir(
    xdg: Option<OsString>,
    windows_base: Option<OsString>,
    home: Option<OsString>,
    home_tail: &[&str],
    windows: bool,
) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| {
        v.filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if let Some(dir) = absolute(xdg) {
        return Some(dir);
    }
    if windows {
        return absolute(windows_base);
    }
    let mut dir = absolute(home)?;
    dir.extend(home_tail);
    Some(dir)
}

/// `cornacai/config.toml` in the user's config directory:
/// `$XDG_CONFIG_HOME` when absolute, else `%APPDATA%` on Windows and
/// `~/.config` elsewhere.
pub(crate) fn config_path() -> Option<PathBuf> {
    let dir = base_dir(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("APPDATA"),
        std::env::var_os("HOME"),
        &[".config"],
        cfg!(windows),
    )?;
    Some(dir.join("cornacai").join("config.toml"))
}

/// `cornacai/sessions.jsonl` in the user's state directory:
/// `$XDG_STATE_HOME` when absolute, else `%LOCALAPPDATA%` on Windows and
/// `~/.local/state` elsewhere.
pub(crate) fn sessions_path() -> Option<PathBuf> {
    let dir = base_dir(
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("HOME"),
        &[".local", "state"],
        cfg!(windows),
    )?;
    Some(dir.join("cornacai").join("sessions.jsonl"))
}

/// On Windows, where Cornacai once kept a file under `HOME` (set by Git
/// Bash): `tail` under `$HOME`. Copied to the new place once, with a
/// notice, when only the old one exists.
pub(crate) fn move_from_home(new: &Path, tail: &[&str]) -> Option<String> {
    if !cfg!(windows) || new.exists() {
        return None;
    }
    let mut old = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
    old.extend(tail);
    if !old.is_file() {
        return None;
    }
    if let Some(dir) = new.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    std::fs::copy(&old, new).ok()?;
    Some(format!(
        "{} is now read from {}; it was copied there, and the old file can go.",
        old.display(),
        new.display()
    ))
}

/// An agent Cornacai knows how to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KnownAgent {
    /// Its name, for people.
    pub name: &'static str,
    /// Its launch command.
    pub command: &'static [&'static str],
    /// How to install it.
    pub install: &'static str,
}

/// The agents looked for on `PATH` when none is configured. The
/// marketplace's `agent` listings are the longer list
/// (`rich plugin search --kind agent`).
pub(crate) const KNOWN_AGENTS: &[KnownAgent] = &[
    KnownAgent {
        name: "Claude Agent (ACP adapter)",
        command: &["claude-agent-acp"],
        install: "npm install -g @agentclientprotocol/claude-agent-acp",
    },
    // The same adapter under its old name, which still runs; its package
    // is deprecated in favour of the one above.
    KnownAgent {
        name: "Claude Code (old ACP adapter)",
        command: &["claude-code-acp"],
        install: "npm install -g @agentclientprotocol/claude-agent-acp (it replaces \
                  @zed-industries/claude-code-acp)",
    },
    KnownAgent {
        name: "Gemini CLI",
        command: &["gemini", "--experimental-acp"],
        install: "npm install -g @google/gemini-cli",
    },
    KnownAgent {
        name: "Codex (ACP adapter)",
        command: &["codex-acp"],
        install: "see github.com/zed-industries/codex-acp",
    },
];

/// How a known agent's user signs in by themselves, outside Cornacai, for
/// an agent that offers no sign-in Cornacai can run. `argv` is the command
/// Cornacai starts the agent with; the agent is known by its program's file
/// name (with or without a path or an extension such as `.cmd`). For
/// Claude's adapter the step is that same command with its own sign-in
/// arguments, ready to paste: it needs no separate `claude` install.
pub(crate) fn sign_in_hint(argv: &[String]) -> Option<String> {
    let program = argv.first()?;
    // Either separator: a Windows path is read on any system.
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = file.split_once('.').map_or(file, |(stem, _)| stem);
    let with = |args: &[&str]| {
        let words = argv.iter().map(String::as_str).chain(args.iter().copied());
        words.map(quoted).collect::<Vec<_>>().join(" ")
    };
    match name {
        "claude-agent-acp" | "claude-code-acp" => Some(format!(
            "in another terminal, run `{}` (a Claude subscription) or `{}` \
             (an Anthropic Console account); or set ANTHROPIC_API_KEY before \
             starting Cornacai",
            with(&["--cli", "auth", "login", "--claudeai"]),
            with(&["--cli", "auth", "login", "--console"]),
        )),
        "gemini" => Some(format!(
            "in another terminal, run `{}` and choose how to sign in; or set \
             GEMINI_API_KEY before starting Cornacai",
            quoted(program)
        )),
        "codex-acp" | "codex" => Some(
            "in another terminal, run `codex login`; or set OPENAI_API_KEY \
             before starting Cornacai"
                .to_string(),
        ),
        _ => None,
    }
}

/// `word` as a shell reads it back: in double quotes when it has a space.
fn quoted(word: &str) -> String {
    if word.contains(char::is_whitespace) {
        format!("\"{word}\"")
    } else {
        word.to_string()
    }
}

/// rs-rich-cli's plugin install directory, where `rich plugin install`
/// records the marketplace's agents: `RICH_PLUGIN_DIR`, else
/// `%LOCALAPPDATA%\\rich\\plugins` on Windows, else
/// `$XDG_DATA_HOME/rich/plugins`, else `~/.local/share/rich/plugins`.
pub(crate) fn rich_plugin_dir() -> Option<PathBuf> {
    // The rule is rs-rich-marketplace's, shared with `rich plugin`.
    InstallDir::from_env().map(|dir| dir.root().to_path_buf())
}

/// The agents recorded from the marketplace in `dir`
/// ([`rich_plugin_dir`]): none when there is no record or it does not
/// read.
pub(crate) fn marketplace_agents(dir: &Path) -> Vec<ListedAgent> {
    AgentList::load(dir)
        .map(|list| list.agents().to_vec())
        .unwrap_or_default()
}

/// An agent to offer: built in, or recorded from the marketplace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentChoice {
    /// Its name, for people.
    pub name: String,
    /// Its launch command.
    pub command: Vec<String>,
    /// How to install it.
    pub install: String,
    /// The marketplace listing it came from, if one did: its id and tier.
    pub listing: Option<(String, String)>,
    /// The environment variables the listing says the agent reads (names
    /// only: Cornacai sets none of them).
    pub env: Vec<String>,
}

impl AgentChoice {
    /// Whether its program is installed.
    pub(crate) fn installed(&self) -> bool {
        self.command.first().is_some_and(|program| on_path(program))
    }
}

/// Every agent Cornacai can offer: [`KNOWN_AGENTS`], then the marketplace's
/// `listed` agents whose command is not one of those.
pub(crate) fn agent_choices(listed: &[ListedAgent]) -> Vec<AgentChoice> {
    let mut choices: Vec<AgentChoice> = KNOWN_AGENTS
        .iter()
        .map(|agent| AgentChoice {
            name: agent.name.to_string(),
            command: agent.command.iter().map(|s| s.to_string()).collect(),
            install: agent.install.to_string(),
            listing: None,
            env: Vec::new(),
        })
        .collect();
    for agent in listed {
        let command = agent.argv();
        if choices.iter().any(|c| c.command == command) {
            continue;
        }
        choices.push(listed_choice(agent));
    }
    choices
}

/// A marketplace listing as an agent to offer.
fn listed_choice(agent: &ListedAgent) -> AgentChoice {
    AgentChoice {
        name: crate::clean::clean(agent.name()),
        command: agent.argv(),
        install: crate::clean::clean(agent.install()),
        listing: Some((agent.id().to_string(), agent.tier().as_str().to_string())),
        env: agent.env().to_vec(),
    }
}

/// The agent recorded from marketplace listing `id` in `dir`
/// ([`rich_plugin_dir`]), read and checked again on each start; an error
/// in words when the record does not read or no longer holds it.
pub(crate) fn listed_agent(dir: Option<&Path>, id: &str) -> Result<AgentChoice, String> {
    let gone = || {
        format!(
            "the configuration names the marketplace agent `{id}`, which is not installed: \
             `rich plugin install {id}` records it again, or give another agent with --agent"
        )
    };
    let dir = dir.ok_or_else(gone)?;
    let list = match AgentList::load(dir) {
        Ok(list) => list,
        Err(e) => {
            return Err(format!(
                "the marketplace agents in {} did not read ({e}), so `{id}` cannot start",
                dir.display()
            ));
        }
    };
    list.agents()
        .iter()
        .find(|agent| agent.id() == id)
        .map(listed_choice)
        .ok_or_else(gone)
}

/// Whether `program` is an executable file on `PATH` (or a path to one).
pub(crate) fn on_path(program: &str) -> bool {
    find_program(program).is_some()
}

/// The file the system would run for `program`: a path as given, else the
/// first match on `PATH`. On Windows only a name with one of `PATHEXT`'s
/// extensions runs (`.exe`, and npm's `.cmd` shims, which sit beside a
/// shell script of the same name that Windows cannot run).
pub(crate) fn find_program(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    let pathext = std::env::var_os("PATHEXT");
    find_in(program, &paths, pathext.as_deref(), cfg!(windows), runnable)
}

/// Whether `path` is a file the system would run: on Unix, one with an
/// execute bit, as the shell's own search skips the others.
fn runnable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// [`find_program`] over the given `PATH` and `PATHEXT`, as on Windows
/// when `windows`.
fn find_in(
    program: &str,
    paths: &std::ffi::OsStr,
    pathext: Option<&std::ffi::OsStr>,
    windows: bool,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let candidates = |base: PathBuf| -> Vec<PathBuf> {
        if !windows {
            return vec![base];
        }
        let has_extension = base
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| !e.is_empty());
        let exts = pathext
            .and_then(|p| p.to_str())
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .collect::<Vec<_>>();
        let mut out = Vec::new();
        if has_extension {
            out.push(base.clone());
        }
        for ext in exts {
            let mut name = base.as_os_str().to_owned();
            name.push(&ext);
            out.push(PathBuf::from(name));
        }
        out
    };
    let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
    if program.contains(separators) {
        return candidates(PathBuf::from(program))
            .into_iter()
            .find(|p| is_file(p));
    }
    std::env::split_paths(paths)
        .flat_map(|dir| candidates(dir.join(program)))
        .find(|p| is_file(p))
}

/// The command that starts `argv`: its program found as [`find_program`]
/// finds it, so that on Windows an npm-installed agent (a `.cmd` shim)
/// starts; the program as given when it is not found, for the error.
pub(crate) fn agent_command(argv: &[String]) -> Option<std::process::Command> {
    let (program, args) = argv.split_first()?;
    let found = find_program(program);
    let mut command = std::process::Command::new(found.as_deref().unwrap_or(Path::new(program)));
    command.args(args);
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The marketplace offers agents of the protocol version the client
    /// speaks: rs-rich-marketplace's `ACP_VERSION` is rs-rich-acp's newest.
    #[test]
    fn the_marketplace_and_the_client_agree_on_the_acp_version() {
        assert_eq!(
            rich_marketplace::ACP_VERSION,
            u64::from(*rich_acp::SUPPORTED_PROTOCOL_VERSIONS.end())
        );
    }

    /// [`find_in`] over a fake file system holding `files`, as a path: a
    /// string would read `/npm\x.cmd` on Windows, where `join` puts a
    /// backslash, and never equal the `/npm/x.cmd` it names.
    fn find(program: &str, path: &[&str], windows: bool, files: &[&str]) -> Option<PathBuf> {
        let path = std::env::join_paths(path).unwrap();
        find_in(
            program,
            &path,
            Some(std::ffi::OsStr::new(".COM;.EXE;.BAT;.CMD")),
            windows,
            |p: &Path| files.iter().any(|f| Path::new(f) == p),
        )
    }

    #[test]
    fn known_agents_say_how_to_sign_in() {
        let argv = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let claude = sign_in_hint(&argv(&["claude-agent-acp"])).unwrap();
        assert!(claude.contains("`claude-agent-acp --cli auth login --claudeai`"));
        assert!(claude.contains("--console"));
        // A Windows path with a space is quoted, and the shim is kept.
        let windows = sign_in_hint(&argv(&["C:\\Program Files\\npm\\claude-agent-acp.cmd"]));
        assert!(windows.unwrap().contains(
            "`\"C:\\Program Files\\npm\\claude-agent-acp.cmd\" --cli auth login --claudeai`"
        ));
        assert!(sign_in_hint(&argv(&["/usr/bin/gemini", "--experimental-acp"])).is_some());
        assert_eq!(sign_in_hint(&argv(&["my-agent"])), None);
        assert_eq!(sign_in_hint(&[]), None);
    }

    #[test]
    fn on_windows_an_npm_agent_is_found_by_its_cmd_shim_not_its_shell_script() {
        // npm puts `claude-code-acp` (a shell script), `.cmd` and `.ps1`
        // side by side; Windows runs only the `.cmd`.
        let npm = [
            "/npm/claude-code-acp",
            "/npm/claude-code-acp.cmd",
            "/npm/claude-code-acp.ps1",
        ];
        assert_eq!(
            find("claude-code-acp", &["/bin", "/npm"], true, &npm).as_deref(),
            Some(Path::new("/npm/claude-code-acp.cmd"))
        );
        assert_eq!(
            find(
                "claude-code-acp",
                &["/npm"],
                true,
                &["/npm/claude-code-acp"]
            ),
            None
        );
        assert_eq!(
            find("claude-code-acp", &["/npm"], false, &npm).as_deref(),
            Some(Path::new("/npm/claude-code-acp"))
        );
        assert_eq!(
            find("gemini.exe", &["/bin"], true, &["/bin/gemini.exe"]).as_deref(),
            Some(Path::new("/bin/gemini.exe"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn on_unix_a_file_that_cannot_run_is_passed_over_for_a_later_one() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("cornacai-path-{}", std::process::id()));
        let (first, second) = (base.join("a"), base.join("b"));
        for (dir, mode) in [(&first, 0o644), (&second, 0o755)] {
            std::fs::create_dir_all(dir).unwrap();
            let file = dir.join("some-agent-acp");
            std::fs::write(&file, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let path = std::env::join_paths([&first, &second]).unwrap();
        let found = find_in("some-agent-acp", &path, None, false, runnable);
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(found, Some(second.join("some-agent-acp")));
    }

    #[test]
    fn the_renamed_claude_adapter_is_offered_first() {
        assert_eq!(KNOWN_AGENTS[0].command, ["claude-agent-acp"]);
        assert!(
            KNOWN_AGENTS[0]
                .install
                .contains("@agentclientprotocol/claude-agent-acp")
        );
        assert!(
            KNOWN_AGENTS
                .iter()
                .any(|a| a.command == ["claude-code-acp"])
        );
    }

    #[test]
    fn a_config_reads_commands_and_capabilities() {
        let config = Config::parse(
            "agent = \"gemini --experimental-acp\"\nshell = [\"bash\", \"-l\"]\n\
             [capabilities]\nterminal = false\n",
        )
        .unwrap();
        assert_eq!(
            config.agent.unwrap(),
            AgentSetting::Command(["gemini", "--experimental-acp"].map(String::from).to_vec())
        );
        assert_eq!(config.shell.unwrap(), ["bash", "-l"].map(String::from));
        assert!(config.read && config.write && !config.terminal);
        assert!(!config.pty);
        assert!(Config::parse("[terminal]\npty = true\n").unwrap().pty);
        assert!(!config.keep_conversations);
        assert!(
            Config::parse("[sessions]\nkeep_conversations = true\n")
                .unwrap()
                .keep_conversations
        );
        assert!(Config::parse("[sessions]\nkeep_conversations = 1\n").is_err());
        assert!(Config::parse("[capabilities]\nread = 1\n").is_err());
        assert!(Config::parse("[terminal]\npty = \"yes\"\n").is_err());
        assert_eq!(config.cancel_grace, crate::app::CANCEL_GRACE);
        let grace = |text: &str| Config::parse(text).map(|c| c.cancel_grace);
        assert_eq!(
            grace("[turn]\ncancel_grace = 2.5\n").unwrap(),
            std::time::Duration::from_millis(2500)
        );
        assert_eq!(
            grace("[turn]\ncancel_grace = 30\n").unwrap(),
            std::time::Duration::from_secs(30)
        );
        for bad in ["0", "-1", "\"10\"", "99999"] {
            assert!(
                grace(&format!("[turn]\ncancel_grace = {bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_marketplaces_agents_follow_the_built_in_ones() {
        let dir = std::env::temp_dir().join(format!("cornacai-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(marketplace_agents(&dir).is_empty());
        std::fs::create_dir_all(&dir).unwrap();
        // As `rich plugin install` writes it: one new agent, one whose name
        // holds a C1 control (refused by the listing's rules since #964, so
        // skipped), one that is a built-in one again (left out), and a
        // broken entry (skipped).
        std::fs::write(
            dir.join("agents.json"),
            r#"{"schema_version": 1, "agents": [
                {"id": "echo-agent", "name": "Echo Agent", "tier": "community",
                 "version": "1.4.0", "command": "echo-agent", "args": ["--acp"],
                 "install": "npm install -g @example/echo-agent"},
                {"id": "c1-agent", "name": "C1\u009b2J Agent", "tier": "community",
                 "version": "1.0.0", "command": "c1-agent"},
                {"id": "claude", "name": "Claude again", "tier": "reviewed", "version": "1.0.0",
                 "command": "claude-code-acp"},
                {"id": "broken"}
            ]}"#,
        )
        .unwrap();
        let listed = marketplace_agents(&dir);
        assert_eq!(listed.len(), 2);
        let choices = agent_choices(&listed);
        assert_eq!(choices.len(), KNOWN_AGENTS.len() + 1);
        let echo = choices.last().unwrap();
        assert_eq!(echo.command, ["echo-agent", "--acp"]);
        assert_eq!(
            echo.listing,
            Some(("echo-agent".to_string(), "community".to_string()))
        );
        assert!(
            !choices.iter().any(|choice| choice.name.contains('\u{9b}')),
            "a C1 control reached a choice"
        );
        assert!(!echo.installed());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn saving_the_agent_keeps_the_rest() {
        let dir = std::env::temp_dir().join(format!("cornacai-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        // A multi-line list, and a key that starts with `agent` too.
        std::fs::write(
            &path,
            "# mine\nagent = [\n  \"old\",\n  \"--x\",\n]\nagents_note = 1\n\
             [capabilities]\nwrite = false\n",
        )
        .unwrap();
        let new = AgentSetting::Command(vec!["new".into(), "--acp".into()]);
        Config::save_agent(&path, &new).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# mine\n"), "{text}");
        assert!(text.contains("agents_note = 1"), "{text}");
        let config = Config::load(&path).unwrap();
        assert_eq!(config.agent, Some(new));
        assert!(!config.write);
        // A listing, saved as an inline table.
        let listed = AgentSetting::Listing("echo-agent".into());
        Config::save_agent(&path, &listed).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("agent = { listing = \"echo-agent\" }"),
            "{text}"
        );
        assert_eq!(Config::load(&path).unwrap().agent, Some(listed));
        // A file that is not TOML is left as it is, and the error says what
        // to add.
        std::fs::write(&path, "agent = [\n").unwrap();
        let error = Config::save_agent(&path, &AgentSetting::Command(vec!["x".into()]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("agent = [\"x\"]"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "agent = [\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A misspelt key is not silent: it warns, and louder where it could
    /// leave a capability on.
    #[test]
    fn unknown_keys_warn_and_known_ones_must_read() {
        let config = Config::parse("agnet = \"x\"\n[capabilities]\nwrites = false\n").unwrap();
        let warnings = config.warnings();
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].text.contains("`agnet`") && !warnings[0].loud);
        assert!(warnings[1].text.contains("`capabilities.writes`") && warnings[1].loud);
        assert!(config.write);
        let error = Config::parse("[capabilities]\nwrite = \"no\"\n").unwrap_err();
        assert!(matches!(&error, ConfigError::Invalid { key, .. } if key == "capabilities.write"));
        let error = Config::parse("a = 1\nb = = 2\n").unwrap_err();
        assert!(
            matches!(error, ConfigError::Parse { line: Some(2), .. }),
            "{error:?}"
        );
        assert!(Config::parse("capabilities = 1\n").is_err());
        // The look: a theme that exists, and a stylesheet's path.
        let config =
            Config::parse("[look]\ntheme = \"tide-light\"\nstylesheet = \"my.css\"\n").unwrap();
        assert_eq!(config.theme.as_deref(), Some("tide-light"));
        assert_eq!(
            sheet_path(config.stylesheet.as_deref().unwrap(), Some(Path::new("/c"))),
            Path::new("/c/my.css")
        );
        assert_eq!(
            sheet_path(Path::new("/a/b.css"), Some(Path::new("/c"))),
            Path::new("/a/b.css")
        );
        assert!(Config::parse("[look]\ntheme = \"auto\"\n").is_ok());
        let error = Config::parse("[look]\ntheme = \"no-such\"\n").unwrap_err();
        assert!(
            error.to_string().contains("`look.theme`: a theme's name"),
            "{error}"
        );
        assert!(Config::parse("[look]\nstylesheet = 1\n").is_err());
        assert_eq!(
            Config::parse("[look]\nthem = 1\n")
                .unwrap()
                .warnings()
                .len(),
            1
        );
        assert!(Config::parse("agent = { listing = \"\" }\n").is_err());
        let error = Config::load(Path::new("/")).unwrap_err();
        assert!(std::error::Error::source(&error).is_some(), "{error}");
    }

    /// Only an absolute XDG directory counts; Windows has its own bases.
    #[test]
    fn files_live_where_each_system_keeps_them() {
        let abs = std::env::temp_dir();
        let os = |p: &Path| Some(OsString::from(p));
        let rel = || Some(OsString::from("rel"));
        assert_eq!(
            base_dir(os(&abs.join("x")), None, os(&abs), &[".config"], false),
            Some(abs.join("x"))
        );
        assert_eq!(
            base_dir(rel(), None, os(&abs), &[".config"], false),
            Some(abs.join(".config"))
        );
        assert_eq!(base_dir(None, None, rel(), &[".config"], false), None);
        let windows = base_dir(None, os(&abs), None, &[".config"], true);
        assert_eq!(windows, Some(abs.clone()));
        assert_eq!(base_dir(rel(), rel(), os(&abs), &[".config"], true), None);
    }

    #[test]
    fn a_listing_is_resolved_from_the_marketplace_record() {
        let dir = std::env::temp_dir().join(format!("cornacai-listing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("agents.json"),
            r#"{"schema_version": 1, "agents": [
                {"id": "echo-agent", "name": "Echo", "tier": "community", "version": "1.0.0",
                 "command": "echo-agent", "args": ["--acp"], "env": ["ECHO_KEY"]}
            ]}"#,
        )
        .unwrap();
        let found = listed_agent(Some(&dir), "echo-agent").unwrap();
        assert_eq!(found.command, ["echo-agent", "--acp"]);
        assert_eq!(found.env, ["ECHO_KEY"]);
        let gone = listed_agent(Some(&dir), "removed").unwrap_err();
        assert!(gone.contains("rich plugin install removed"), "{gone}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
