//! The session store: the sessions Cornacai has opened, so one can be
//! reopened later with `session/load`, in Cornacai's state directory
//! (`cornacai/sessions.jsonl`; see `config::sessions_path`). Its format
//! is [`docs/formats/cornacai-sessions.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/cornacai-sessions/).
//!
//! Only what reopening needs is kept, one JSON object a line: the format's
//! version (`"schema": 1`), the session's id, the agent (its launch
//! command), the workspace, its title and when it was last used. The
//! conversation itself is the agent's to keep: `session/load` replays it.
//!
//! The file is rewritten whole on each change (written aside, then renamed
//! over it), newest first, and holds at most [`MAX_SESSIONS`]. A line of a
//! newer schema, and the fields a newer version added to a line of this
//! one, are kept as they were; a line that does not read is dropped. Each
//! change holds an advisory lock on `sessions.jsonl.lock` beside it, so two
//! Cornacai processes do not lose each other's change. On Unix the file is
//! `0600` and its directory `0700`, checked on each write.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

/// The most sessions the store keeps; the least recently used go first.
pub(crate) const MAX_SESSIONS: usize = 200;

/// The schema this version writes, and the newest it reads.
const SCHEMA: u64 = 1;

/// The longest session id kept, in bytes.
const MAX_ID_BYTES: usize = 1024;

/// A session as the store keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoredSession {
    /// The agent's id for it.
    pub id: String,
    /// The agent it belongs to: its launch command, as one line.
    pub agent: String,
    /// Its workspace.
    pub cwd: PathBuf,
    /// Its title when last seen.
    pub title: String,
    /// When it was last used, in seconds since the Unix epoch.
    pub last_used: u64,
    /// The fields of its line this version does not know, kept as they
    /// were.
    extra: Map<String, Value>,
}

impl StoredSession {
    /// A session to keep, with no other field.
    pub(crate) fn new(
        id: impl Into<String>,
        agent: impl Into<String>,
        cwd: impl Into<PathBuf>,
        title: impl Into<String>,
        last_used: u64,
    ) -> StoredSession {
        StoredSession {
            id: id.into(),
            agent: agent.into(),
            cwd: cwd.into(),
            title: title.into(),
            last_used,
            extra: Map::new(),
        }
    }

    fn to_json(&self) -> Value {
        let mut line = self.extra.clone();
        line.insert("schema".into(), SCHEMA.into());
        line.insert("id".into(), self.id.clone().into());
        line.insert("agent".into(), self.agent.clone().into());
        line.insert("cwd".into(), self.cwd.to_string_lossy().into_owned().into());
        line.insert("title".into(), self.title.clone().into());
        line.insert("lastUsed".into(), self.last_used.into());
        Value::Object(line)
    }

    fn from_json(value: &Value) -> Option<StoredSession> {
        let object = value.as_object()?;
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
        let id = text("id").filter(|id| storable_id(id))?;
        let mut extra = object.clone();
        for key in ["schema", "id", "agent", "cwd", "title", "lastUsed"] {
            extra.remove(key);
        }
        Some(StoredSession {
            id,
            agent: text("agent")?,
            cwd: PathBuf::from(text("cwd")?),
            title: text("title").unwrap_or_default(),
            last_used: object.get("lastUsed").and_then(Value::as_u64).unwrap_or(0),
            extra,
        })
    }
}

/// Whether the agent's session id `id` is kept: not empty, at most
/// [`MAX_ID_BYTES`], and with no control or hidden character (it is
/// printed by `--sessions`, and typed back with `--resume`).
pub(crate) fn storable_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && !id
            .chars()
            .any(|c| c.is_control() || crate::clean::is_hidden(c))
}

/// One line of the file, as read.
enum Line {
    /// A session of this schema.
    Session(StoredSession),
    /// A line of a newer schema: kept, as it was, to the end of the file.
    Newer(String),
}

/// `line` as the store reads it; `None` for a line it drops.
fn read_line(line: &str) -> Option<Line> {
    let value: Value = serde_json::from_str(line).ok()?;
    let schema = value.get("schema").map_or(Some(SCHEMA), Value::as_u64)?;
    if schema > SCHEMA {
        return value
            .is_object()
            .then(|| Line::Newer(line.trim().to_string()));
    }
    StoredSession::from_json(&value).map(Line::Session)
}

/// A line read and written back, as a rewrite of the file would: for the
/// fuzz target and the format's golden test.
pub(crate) fn reread_line(line: &str) -> Option<String> {
    match read_line(line)? {
        Line::Session(session) => Some(session.to_json().to_string()),
        Line::Newer(line) => Some(line),
    }
}

/// The store, a file of sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    /// A store in the file at `path` (made when first written).
    pub(crate) fn new(path: impl Into<PathBuf>) -> SessionStore {
        SessionStore { path: path.into() }
    }

    /// The file.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Every line of the file that reads: the sessions, and the lines of a
    /// newer schema.
    fn read(&self) -> (Vec<StoredSession>, Vec<String>) {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return (Vec::new(), Vec::new());
        };
        let (mut sessions, mut newer) = (Vec::new(), Vec::new());
        for line in text.lines().filter_map(read_line) {
            match line {
                Line::Session(session) => sessions.push(session),
                Line::Newer(line) => newer.push(line),
            }
        }
        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_used));
        (sessions, newer)
    }

    /// Every session kept, most recently used first. A missing file is an
    /// empty store.
    pub(crate) fn list(&self) -> Vec<StoredSession> {
        self.read().0
    }

    /// The sessions of `agent` in `cwd`, most recently used first: the
    /// ones that can be reopened here.
    pub(crate) fn sessions_of(&self, agent: &str, cwd: &Path) -> Vec<StoredSession> {
        self.list()
            .into_iter()
            .filter(|s| s.agent == agent && s.cwd == cwd)
            .collect()
    }

    /// The session `id` of `agent`, if kept.
    pub(crate) fn get(&self, agent: &str, id: &str) -> Option<StoredSession> {
        self.list()
            .into_iter()
            .find(|s| s.agent == agent && s.id == id)
    }

    /// Reads the file, lets `change` change its sessions (it says whether
    /// it did), and writes them back if so: under the file's lock, so a
    /// change another process makes meanwhile is not lost.
    fn change(&self, change: impl FnOnce(&mut Vec<StoredSession>) -> bool) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            private_dir(dir)?;
        }
        let _lock = self.lock()?;
        let (mut sessions, newer) = self.read();
        if !change(&mut sessions) {
            return Ok(());
        }
        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_used));
        sessions.truncate(MAX_SESSIONS);
        self.write(&sessions, &newer)
    }

    /// Keeps `session`, replacing the one with its id and agent (whose
    /// other fields it keeps). An id that is not [storable](storable_id)
    /// is not kept.
    pub(crate) fn remember(&self, session: StoredSession) -> io::Result<()> {
        if !storable_id(&session.id) {
            return Ok(());
        }
        self.change(|sessions| {
            let mut session = session;
            if let Some(at) = sessions
                .iter()
                .position(|s| s.id == session.id && s.agent == session.agent)
            {
                let old = sessions.remove(at);
                for (key, value) in old.extra {
                    session.extra.entry(key).or_insert(value);
                }
            }
            sessions.insert(0, session);
            true
        })
    }

    /// Sets the title of session `id` of `agent`, if kept.
    pub(crate) fn retitle(&self, agent: &str, id: &str, title: &str) -> io::Result<()> {
        self.change(
            |sessions| match sessions.iter_mut().find(|s| s.agent == agent && s.id == id) {
                Some(session) if session.title != title => {
                    session.title = title.to_owned();
                    true
                }
                _ => false,
            },
        )
    }

    /// Forgets session `id` of `agent`.
    #[cfg(test)]
    pub(crate) fn forget(&self, agent: &str, id: &str) -> io::Result<()> {
        self.change(|sessions| {
            let before = sessions.len();
            sessions.retain(|s| !(s.id == id && s.agent == agent));
            sessions.len() != before
        })
    }

    /// The store's advisory lock, held until dropped: `sessions.jsonl.lock`
    /// beside the file, made readable by the user only.
    fn lock(&self) -> io::Result<std::fs::File> {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".lock");
        let file = private_file(Path::new(&name), false)?;
        file.lock()?;
        Ok(file)
    }

    fn write(&self, sessions: &[StoredSession], newer: &[String]) -> io::Result<()> {
        use std::io::Write;
        let mut text = String::new();
        for session in sessions {
            text.push_str(&session.to_json().to_string());
            text.push('\n');
        }
        for line in newer {
            text.push_str(line);
            text.push('\n');
        }
        let mut aside = self.path.as_os_str().to_owned();
        aside.push(format!(".{}", std::process::id()));
        let aside = PathBuf::from(aside);
        let mut file = private_file(&aside, true)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        // `rename` replaces the file on every system.
        std::fs::rename(&aside, &self.path)
    }
}

/// One entry of a conversation as Cornacai keeps it beside the store:
/// who spoke (`user`, `agent`, `thought`, `tool`, `notice`) and the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    /// `user`, `agent`, `thought`, `tool` or `notice`.
    pub kind: String,
    /// The text: a prompt, an answer's Markdown, a tool call's line.
    pub text: String,
}

/// The most of a conversation kept, in bytes of text: its end.
const KEPT_BYTES: usize = 4 << 20;

/// A stable name for a file from `agent` and `id` (FNV-1a, 64 bits): an
/// agent's session id is not a file name.
fn kept_name(agent: &str, id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in agent.bytes().chain([0]).chain(id.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.jsonl")
}

impl SessionStore {
    /// Where the conversation of session `id` of `agent` is kept: a file
    /// in `conversations/` beside the store.
    fn conversation_path(&self, agent: &str, id: &str) -> Option<PathBuf> {
        let dir = self.path.parent()?.join("conversations");
        Some(dir.join(kept_name(agent, id)))
    }

    /// Keeps `entries` as the conversation of session `id` of `agent`,
    /// replacing what was kept: one JSON object a line, readable by the
    /// user only. A conversation larger than 4 MiB keeps its end.
    pub(crate) fn keep_conversation(
        &self,
        agent: &str,
        id: &str,
        entries: &[Kept],
    ) -> io::Result<()> {
        use std::io::Write;
        if !storable_id(id) || entries.is_empty() {
            return Ok(());
        }
        let Some(path) = self.conversation_path(agent, id) else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        let mut lines: Vec<String> = Vec::new();
        let mut bytes = 0;
        for entry in entries.iter().rev() {
            bytes += entry.text.len();
            if bytes > KEPT_BYTES && !lines.is_empty() {
                break;
            }
            lines.push(
                serde_json::json!({"v": SCHEMA, "kind": entry.kind, "text": entry.text})
                    .to_string(),
            );
        }
        lines.reverse();
        let mut aside = path.as_os_str().to_owned();
        aside.push(format!(".{}", std::process::id()));
        let aside = PathBuf::from(aside);
        let mut file = private_file(&aside, true)?;
        file.write_all(lines.join("\n").as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&aside, &path)
    }

    /// The conversation kept for session `id` of `agent`: empty when none
    /// is. Lines that do not read are skipped.
    pub(crate) fn conversation(&self, agent: &str, id: &str) -> Vec<Kept> {
        let Some(path) = self.conversation_path(agent, id) else {
            return Vec::new();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).ok()?;
                Some(Kept {
                    kind: value.get("kind")?.as_str()?.to_string(),
                    text: value.get("text")?.as_str()?.to_string(),
                })
            })
            .collect()
    }
}

/// Opens `path` for writing (emptied when `truncate`), made, and kept,
/// readable and writable by the user only on Unix.
fn private_file(path: &Path, truncate: bool) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(truncate);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        if file.metadata()?.permissions().mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    options.open(path)
}

/// Makes `dir` if need be, and keeps it readable by the user only on
/// Unix: session ids name conversations.
fn private_dir(dir: &Path) -> io::Result<()> {
    if !dir.is_dir() {
        std::fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Now, in seconds since the Unix epoch.
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How long ago `then` was, from `now`, for people: "just now",
/// "5 min ago", "3 h ago", "2 days ago".
pub(crate) fn ago(then: u64, now: u64) -> String {
    let seconds = now.saturating_sub(then);
    match seconds {
        0..60 => "just now".to_string(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        86_400..172_800 => "yesterday".to_string(),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, agent: &str, cwd: &str, last_used: u64) -> StoredSession {
        StoredSession::new(id, agent, cwd, format!("Title {id}"), last_used)
    }

    #[test]
    fn the_store_keeps_sessions_newest_first_and_replaces_by_id() {
        let dir = std::env::temp_dir().join(format!("cornacai-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SessionStore::new(dir.join("state").join("sessions.jsonl"));
        assert!(store.list().is_empty());
        store.remember(session("a", "agent", "/w", 10)).unwrap();
        store.remember(session("b", "agent", "/w", 20)).unwrap();
        store.remember(session("c", "other", "/w", 30)).unwrap();
        store
            .remember(session("d", "agent", "/elsewhere", 40))
            .unwrap();
        let ids = |list: Vec<StoredSession>| list.into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(store.list()), ["d", "c", "b", "a"]);
        assert_eq!(ids(store.sessions_of("agent", Path::new("/w"))), ["b", "a"]);
        // Used again: first, with one entry.
        store.remember(session("a", "agent", "/w", 50)).unwrap();
        assert_eq!(ids(store.sessions_of("agent", Path::new("/w"))), ["a", "b"]);
        store.retitle("agent", "b", "Renamed").unwrap();
        assert_eq!(store.get("agent", "b").unwrap().title, "Renamed");
        store.forget("agent", "b").unwrap();
        assert_eq!(ids(store.sessions_of("agent", Path::new("/w"))), ["a"]);
        // A line that does not read is skipped, not fatal.
        let mut text = std::fs::read_to_string(store.path()).unwrap();
        text.push_str("not json\n{\"id\": \"\"}\n");
        std::fs::write(store.path(), text).unwrap();
        assert_eq!(store.list().len(), 3);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("state"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_store_holds_at_most_its_limit() {
        let dir = std::env::temp_dir().join(format!("cornacai-store-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SessionStore::new(dir.join("sessions.jsonl"));
        let many: Vec<StoredSession> = (0..MAX_SESSIONS as u64 + 5)
            .map(|i| session(&i.to_string(), "agent", "/w", i))
            .collect();
        std::fs::create_dir_all(&dir).unwrap();
        store.write(&many, &[]).unwrap();
        store
            .remember(session("new", "agent", "/w", 10_000))
            .unwrap();
        let list = store.list();
        assert_eq!(list.len(), MAX_SESSIONS);
        assert_eq!(list[0].id, "new");
        assert!(!list.iter().any(|s| s.id == "0"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ages_read_as_people_say_them() {
        assert_eq!(ago(100, 130), "just now");
        assert_eq!(ago(0, 300), "5 min ago");
        assert_eq!(ago(0, 3 * 3600), "3 h ago");
        assert_eq!(ago(0, 90_000), "yesterday");
        assert_eq!(ago(0, 3 * 86_400), "3 days ago");
        assert_eq!(ago(500, 100), "just now");
    }

    /// A newer version's line, and the fields it added to a line of this
    /// schema, survive a rewrite by this one.
    #[test]
    fn what_a_newer_version_wrote_is_kept() {
        let dir = std::env::temp_dir().join(format!("cornacai-store-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sessions.jsonl");
        std::fs::write(
            &path,
            "{\"schema\":1,\"id\":\"a\",\"agent\":\"x\",\"cwd\":\"/w\",\"title\":\"A\",\
             \"lastUsed\":1,\"pinned\":true}\n\
             {\"schema\":2,\"id\":\"b\",\"future\":[1,2]}\n",
        )
        .unwrap();
        let store = SessionStore::new(&path);
        store.remember(session("c", "x", "/w", 5)).unwrap();
        store.retitle("x", "a", "Renamed").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"pinned\":true"), "{text}");
        assert!(
            text.contains("{\"schema\":2,\"id\":\"b\",\"future\":[1,2]}"),
            "{text}"
        );
        assert!(text.lines().all(|l| l.contains("\"schema\"")), "{text}");
        // Remembered again, a session keeps the fields it had.
        store.remember(session("a", "x", "/w", 9)).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"pinned\":true")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An id an agent chose is printed and typed back: a long one, or one
    /// holding controls or hidden characters, is not kept.
    #[test]
    fn only_plain_ids_are_kept() {
        assert!(storable_id("sess_01HX"));
        assert!(!storable_id(""));
        assert!(!storable_id(&"a".repeat(MAX_ID_BYTES + 1)));
        assert!(!storable_id("a\x1b]52;c;x\x07"));
        assert!(!storable_id("a\u{202e}b"));
        let dir = std::env::temp_dir().join(format!("cornacai-store-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SessionStore::new(dir.join("sessions.jsonl"));
        store.remember(session("a\x1bb", "x", "/w", 1)).unwrap();
        assert!(store.list().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The file and its directory are the user's alone, whatever made them.
    #[cfg(unix)]
    #[test]
    fn the_file_and_its_directory_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cornacai-store-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = dir.join("sessions.jsonl");
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        SessionStore::new(&path)
            .remember(session("a", "x", "/w", 1))
            .unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&path), 0o600);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Two processes' changes, made at once, are both kept: each holds the
    /// lock across its read and its write.
    #[test]
    fn changes_made_at_once_are_all_kept() {
        let dir = std::env::temp_dir().join(format!("cornacai-store-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sessions.jsonl");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    // A store of its own, as another process has.
                    let store = SessionStore::new(path);
                    for j in 0..5 {
                        let id = format!("{i}-{j}");
                        store.remember(session(&id, "x", "/w", 1)).unwrap();
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(SessionStore::new(&path).list().len(), 40);
        std::fs::remove_dir_all(&dir).ok();
    }
}
