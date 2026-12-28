//! Cornacai as an intuiTUIve app: [`app`] builds it from [`Options`].
//!
//! The screen, top to bottom: the sessions' tabs and the agent's name; the
//! active session's conversation, which follows its end while the agent
//! writes until the reader scrolls up; its plan; the prompt editor; the
//! key hints. The shell pane (Ctrl+T) opens on the right.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rich_acp::replay::{FakeAgent, ReplayError, Transcript};
use rich_acp::{
    AuthMethod, ClientCapabilities, Connection, CreateTerminalRequest, Implementation,
    InitializeRequest, LoadSessionRequest, NewSessionRequest, NewSessionResponse,
    PermissionOptionKind, PlanEntryStatus, PromptRequest, RequestPermissionRequest,
    RequestPermissionResponse, SessionId, SessionNotification, StopReason, ToolCall,
    ToolCallContent, ToolCallStatus, ToolKind, Workspace,
};
use rich_embed::TerminalPane;
use rich_intuituive::files::path_completer;
use rich_intuituive::prelude::*;
use rich_intuituive::widgets::{
    Decision, DiffOptions, KeyHintsOptions, accepted_text, diff_view_with, key_hints_with, seg,
    seg_gauge, status_bar, tabs,
};
use rich_intuituive::{
    Driver, Origin, Status, StepState, collapsible_with, markdown, scroll_virtual_with, steps,
    switch,
};

use crate::ask;
use crate::bridge::{Bridge, Review, controls_what_runs, display, where_it_is};
use crate::clean::{clean, markup, reveal, reveal_line};
use crate::mention::prompt_request;
use crate::prompt::{self, Choice, Prompt};
use crate::session::{Entry, Queued, Session, Turn};
use crate::store::{Kept, SessionStore, StoredSession, ago, now};
use crate::terminals::AgentTerminals;

/// How Cornacai reaches its agent.
///
/// ```
/// use std::time::Duration;
///
/// use cornacai::Launch;
/// use rich_acp::replay::Transcript;
///
/// let command = Launch::command(["gemini", "--experimental-acp"]);
/// assert!(matches!(command, Launch::Command(argv) if argv[0] == "gemini"));
/// let transcript = Transcript::parse(r#"{"client": {"method": "initialize"}}"#).unwrap();
/// let replay = Launch::replay(transcript, Some(Duration::from_secs(10)));
/// assert!(matches!(replay, Launch::Replay { .. }));
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub enum Launch {
    /// Start this command (the program and its arguments) and speak ACP
    /// on its standard input and output.
    Command(Vec<String>),
    /// Replay a recorded transcript with rs-rich-acp's fake agent: tests,
    /// tapes and demonstrations, with no agent installed. Each step the
    /// client must send waits `timeout` for it, or for ever with `None`.
    #[non_exhaustive]
    Replay {
        /// The recording.
        transcript: Transcript,
        /// How long a client step waits.
        timeout: Option<Duration>,
    },
}

impl Launch {
    /// Start `argv`'s program with its arguments.
    pub fn command<I, S>(argv: I) -> Launch
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Launch::Command(argv.into_iter().map(Into::into).collect())
    }

    /// Replay `transcript` as the agent, each client step waiting
    /// `timeout` for its turn (`None`: for ever).
    pub fn replay(transcript: Transcript, timeout: Option<Duration>) -> Launch {
        Launch::Replay {
            transcript,
            timeout,
        }
    }
}

/// Builds the shell pane, on the app's thread.
type ShellPane = Box<dyn FnOnce() -> TerminalPane>;

/// What [`app`] runs with: the agent, the workspace, what the agent may
/// ask for, and the shell pane. Built with [`Options::new`] and by-value
/// setters.
///
/// `Options` is not `Send`: it may hold the shell pane's builder, which
/// runs on the app's thread.
///
/// ```
/// use std::time::Duration;
///
/// use cornacai::{Launch, Options};
///
/// let options = Options::new(Launch::command(["claude-agent-acp"]), "/home/me/project")
///     .write_files(false)
///     .terminals(false)
///     .cancel_grace(Duration::from_secs(5));
/// assert!(format!("{options:?}").contains("write: false"));
/// ```
#[must_use = "options do nothing until they are passed to `app`"]
pub struct Options {
    launch: Launch,
    cwd: PathBuf,
    read: bool,
    write: bool,
    terminal: bool,
    shell: Option<ShellPane>,
    pty: bool,
    store: Option<SessionStore>,
    keep: bool,
    resume: Option<String>,
    sign_in_command: Option<Vec<String>>,
    cancel_grace: Duration,
    replays: Vec<Transcript>,
    notices: Vec<String>,
    first_prompt: Option<String>,
    start_mode: Option<String>,
    on_turn_end: Option<OnTurnEnd>,
}

/// What a host program is told when a turn ends ([`Options::on_turn_end`]).
type OnTurnEnd = Box<dyn FnMut(&TurnEnd) -> Next + Send>;

/// How a turn ended.
///
/// ```
/// use cornacai::Ended;
///
/// let ended = Ended::Stopped("end_turn".to_string());
/// assert!(matches!(&ended, Ended::Stopped(reason) if reason == "end_turn"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ended {
    /// The agent ended the turn. Its stop reason, as ACP names it:
    /// `end_turn` for a turn that ran to its end, `cancelled`,
    /// `max_tokens`, `max_turn_requests`, `refusal`, or a name of the
    /// agent's own.
    Stopped(String),
    /// The prompt failed: why, in words. It may not have reached the
    /// agent.
    Failed(String),
    /// The agent went away during the turn (it exited, or the person
    /// restarted it with Ctrl+R): why, in words. What it finished is not
    /// known.
    AgentGone(String),
}

/// The end of one turn, as [`Options::on_turn_end`] is told it. Every
/// field is information for the host: it gives the host no way to answer
/// a permission prompt or a review.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TurnEnd {
    /// The agent's id for the session the turn ran in.
    pub session_id: String,
    /// How the turn ended.
    pub ended: Ended,
    /// The agent's last message of the turn, as the agent sent it
    /// (Markdown, not made safe to print); empty when it sent none.
    pub last_message: String,
    /// Whether the turn's prompt was the host's own
    /// ([`Options::first_prompt`], or [`Next::Prompt`]), not the person's.
    pub from_host: bool,
}

/// What a host program wants after a turn ([`Options::on_turn_end`]).
///
/// ```
/// use cornacai::Next;
///
/// let next = Next::Prompt("The tests still fail.".to_string());
/// assert_ne!(next, Next::Wait);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Next {
    /// Nothing: the person goes on, as with no host.
    Wait,
    /// Send this prompt to the same session, shown as the host's. It is
    /// not sent, and the person is told why, when the agent is not
    /// connected or the session is not open.
    Prompt(String),
    /// Close the app: the job is done. The agent stops with it, for every
    /// tab.
    Quit,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("launch", &self.launch)
            .field("cwd", &self.cwd)
            .field("read", &self.read)
            .field("write", &self.write)
            .field("terminal", &self.terminal)
            .field("shell", &self.shell.is_some())
            .field("pty", &self.pty)
            .field("store", &self.store.as_ref().map(SessionStore::path))
            .field("keep_conversations", &self.keep)
            .field("resume", &self.resume)
            .field("sign_in_command", &self.sign_in_command)
            .field("cancel_grace", &self.cancel_grace)
            .field("replays", &self.replays.len())
            .field("first_prompt", &self.first_prompt.is_some())
            .field("start_mode", &self.start_mode)
            .field("on_turn_end", &self.on_turn_end.is_some())
            .finish_non_exhaustive()
    }
}

/// [`Options::cancel_grace`] by default.
pub(crate) const CANCEL_GRACE: Duration = Duration::from_secs(10);

/// How long a prompt for the agent (a permission, a write, a command, a
/// sign-in) takes no key after it opens: what was being typed for the
/// prompt editor when it popped up does not answer it.
pub const PROMPT_GUARD: Duration = Duration::from_millis(500);

/// The smallest terminal Cornacai draws itself in, in columns and rows.
pub(crate) const MIN_SIZE: (u16, u16) = (50, 12);

/// The most updates kept for sessions not open yet.
const MAX_ORPHANS: usize = 1000;
/// The most bytes they take, as JSON.
const ORPHAN_BYTES: usize = 4 << 20;

/// The largest message read from the agent: read into memory it can take
/// many times its size.
const MESSAGE_BYTES: usize = 16 << 20;

/// The largest text, old or new, a write is reviewed hunk by hunk at;
/// a larger write is shown as statistics, to accept or reject whole.
const REVIEW_BYTES: usize = 4 << 20;

/// The most characters of a path a review's first line shows.
const REVIEW_PATH: usize = 240;

/// A review's key row: until it takes keys, that it does not yet; then
/// `keys` (console markup).
fn keys_row(keys: &str) -> Node {
    let ready = signal(false);
    let _ = rich_intuituive::after(PROMPT_GUARD, move |_| ready.set(true));
    let keys = keys.to_string();
    text(move || {
        if ready.get() {
            keys.clone()
        } else {
            "[muted]Keys in a moment: what was typed before this opened is not taken.[/]"
                .to_string()
        }
    })
}

/// How a review's hunks stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tally {
    accepted: usize,
    pending: usize,
    total: usize,
}

/// The tally of `decisions`.
fn review_of(decisions: &[Decision]) -> Tally {
    Tally {
        accepted: decisions
            .iter()
            .filter(|d| **d == Decision::Accepted)
            .count(),
        pending: decisions
            .iter()
            .filter(|d| **d == Decision::Pending)
            .count(),
        total: decisions.len(),
    }
}

/// What the user chose when `y` was pressed with nothing accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unaccepted {
    /// Write the agent's text whole.
    WriteAll,
    /// Back to the review.
    Back,
    /// Refuse the write.
    Refuse,
}

/// `y` with no hunk accepted: asked, not refused silently. Going back has
/// the focus.
fn ask_nothing_accepted(cx: &mut Ctx, then: impl Fn(&mut Ctx, Unaccepted) + 'static) {
    cx.modal_with(prompt::width(80), Size::Auto, prompt::modal(), move || {
        prompt::prompt(
            Prompt {
                title: "Nothing is accepted yet".to_string(),
                head: None,
                foot: Vec::new(),
                body: vec![
                    label(
                        "No hunk of this edit is accepted, so there is nothing to write. \
                         What should happen to it?",
                    )
                    .auto(),
                ],
                fills: false,
                choices: vec![
                    Choice::grant("y", "Write every hunk", "the agent's text, whole"),
                    Choice::safe("b", "Go back", "to the review, to decide hunk by hunk"),
                    Choice::safe("n", "Refuse the write", "the agent is told"),
                ],
                more_keys: String::new(),
            },
            move |cx, choice| {
                cx.pop();
                then(
                    cx,
                    match choice {
                        Some(0) => Unaccepted::WriteAll,
                        Some(2) => Unaccepted::Refuse,
                        _ => Unaccepted::Back,
                    },
                )
            },
        )
    });
}

/// One blank row between a prompt's sections.
fn gap() -> Node {
    label("").fixed(1)
}

/// About how many rows a diff of `old` against `new` takes with three
/// lines of context: its changed lines, the context around each run of
/// them and the headers. An estimate, for a box's height.
fn diff_rows(old: &str, new: &str) -> usize {
    if old.len() + new.len() > SIZED_BYTES {
        return usize::MAX / 4;
    }
    let (added, removed) = diff_size(old, new);
    let lines = old.lines().count().max(new.lines().count());
    // Each run of changes brings its header, its context and a fold.
    let runs = (added + removed).clamp(1, 12);
    // No more than the whole file with its removed lines and a header.
    let whole = new.lines().count().max(lines.min(1)) + removed + 2;
    // (A hunk is a panel: its bottom border is a row too.)
    (added + removed + runs * 9).min(whole + runs) + 1
}

/// The rows a permission's diff or plan keeps at the least, scrolling the
/// rest of the prompt when there is no room for all.
const DIFF_ROWS: u16 = 6;

/// A command set apart as a block: `$` and the line, in full.
fn command_block(line: &str) -> Node {
    label(format!("[b]$[/] [b]{}[/]", markup(line)))
        .padding(1, 2)
        .auto()
}

/// The command a tool call would run and the directory it runs in, when
/// its input names one: for a permission prompt.
fn command_of(call: &ToolCall, cwd: &Path) -> Option<(String, String)> {
    if call.kind != ToolKind::Execute {
        return None;
    }
    let command = ask::command_text(call)?;
    let dir = call
        .raw_input
        .as_ref()
        .and_then(|input| input.get("cwd"))
        .and_then(|d| d.as_str())
        .map(|d| display(Path::new(d), cwd))
        .filter(|d| !d.is_empty() && d != ".")
        .unwrap_or_else(|| "the workspace".to_string());
    Some((command, clean(&dir)))
}

/// `text` on one line, hidden characters revealed, its middle left out past
/// `most` characters: its end tells a file or a variable apart as well.
fn middle_cut(text: &str, most: usize) -> String {
    let text = reveal(text).replace(['\n', '\t'], " ");
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= most {
        return text;
    }
    let half = most / 2;
    let start: String = chars[..half].iter().collect();
    let end: String = chars[chars.len() - half..].iter().collect();
    format!("{start}…{end}")
}

/// The first few of `names`, each cut short, and how many more there are:
/// for a warning, which stays short whatever the agent sends.
fn some_of(names: &[String]) -> String {
    const SHOWN: usize = 4;
    const CHARS: usize = 40;
    let mut words: Vec<String> = names
        .iter()
        .take(SHOWN)
        .map(|name| middle_cut(name, CHARS))
        .collect();
    if names.len() > SHOWN {
        words.push(format!("and {} more", names.len() - SHOWN));
    }
    words.join(", ")
}

/// How many bytes `value` takes as JSON, counted without writing them.
fn json_size(value: &SessionNotification) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

/// "this file" or "3 files".
fn files_word(n: usize) -> String {
    match n {
        1 => "a file".to_string(),
        n => format!("{n} files"),
    }
}

/// How long a control call (initialise, sign in, open, reopen, change the
/// mode) waits for the agent. A prompt is never bounded.
const CONTROL_WAIT: Duration = Duration::from_secs(120);

impl Options {
    /// `launch` in `cwd`, the workspace: the sessions' working directory
    /// and the root the agent's reads and writes through Cornacai are kept
    /// inside. Reads answered (secret-looking files asked about), writes
    /// reviewed, commands asked about; no shell pane, no session file, a
    /// 10 s cancel grace.
    pub fn new(launch: Launch, cwd: impl Into<PathBuf>) -> Options {
        let sign_in_command = match &launch {
            Launch::Command(argv) => Some(argv.clone()),
            Launch::Replay { .. } => None,
        };
        Options {
            sign_in_command,
            launch,
            cwd: cwd.into(),
            read: true,
            write: true,
            terminal: true,
            shell: None,
            pty: false,
            store: None,
            keep: false,
            resume: None,
            cancel_grace: CANCEL_GRACE,
            replays: Vec::new(),
            notices: Vec::new(),
            first_prompt: None,
            start_mode: None,
            on_turn_end: None,
        }
    }

    /// A prompt from the host program, sent once, as soon as the first
    /// session is open: for a program that already knows what it wants
    /// from the agent and uses Cornacai as the screen for that job. The
    /// conversation shows it as the host's. It is sent as plain text, as
    /// given: an `@` in it names no file.
    ///
    /// A sign-in first, or a restart (Ctrl+R) before it went, does not
    /// lose it; once it has gone it is never sent again. With
    /// [`Options::start_mode`], it waits for the mode. Not set by default:
    /// nothing is sent until the person sends it.
    ///
    /// ```
    /// use cornacai::{Launch, Options};
    ///
    /// let options = Options::new(Launch::command(["claude-agent-acp"]), "/home/me/project")
    ///     .first_prompt("Carry out the plan in PLAN.md.");
    /// assert!(format!("{options:?}").contains("first_prompt: true"));
    /// ```
    pub fn first_prompt(mut self, text: impl Into<String>) -> Options {
        self.first_prompt = Some(text.into()).filter(|text: &String| !text.trim().is_empty());
        self
    }

    /// The mode the first session starts in, by the agent's id for it
    /// (`session/set_mode`), whatever mode the agent's own settings open
    /// it in: so a host can choose a mode that asks before it acts. It is
    /// set as soon as the session opens, and again when a restart reopens
    /// it. The person can still change the mode after.
    ///
    /// When the agent does not offer the mode, or refuses it, the person
    /// is told why and nothing of the host's is sent: neither
    /// [`Options::first_prompt`] nor a [`Next::Prompt`]. Ctrl+R tries
    /// again.
    pub fn start_mode(mut self, id: impl Into<String>) -> Options {
        self.start_mode = Some(id.into());
        self
    }

    /// Tell the host program how each turn ended, in any tab: `then` runs
    /// on the app's thread with the [`TurnEnd`], and answers with what it
    /// wants [`Next`]. It should return quickly; the screen waits for it.
    ///
    /// The host learns how turns end and may send a prompt or close the
    /// app. It cannot answer a permission prompt, a review or a sign-in:
    /// those stay the person's.
    ///
    /// ```
    /// use cornacai::{Ended, Launch, Next, Options};
    ///
    /// let options = Options::new(Launch::command(["claude-agent-acp"]), "/home/me/project")
    ///     .first_prompt("Carry out the plan in PLAN.md.")
    ///     .on_turn_end(|turn| match &turn.ended {
    ///         // The job's own check would go here.
    ///         Ended::Stopped(reason) if reason == "end_turn" && turn.from_host => Next::Quit,
    ///         _ => Next::Wait,
    ///     });
    /// assert!(format!("{options:?}").contains("on_turn_end: true"));
    /// ```
    pub fn on_turn_end(mut self, then: impl FnMut(&TurnEnd) -> Next + Send + 'static) -> Options {
        self.on_turn_end = Some(Box::new(then));
        self
    }

    /// Offer `fs/read_text_file` (default on): reads inside the workspace,
    /// each shown in the conversation; secret-looking files asked about.
    pub fn read_files(mut self, on: bool) -> Options {
        self.read = on;
        self
    }

    /// Offer `fs/write_text_file` (default on): each write reviewed as a
    /// diff, inside the workspace.
    pub fn write_files(mut self, on: bool) -> Options {
        self.write = on;
        self
    }

    /// Offer `terminal/*` (default on): each command asked about.
    pub fn terminals(mut self, on: bool) -> Options {
        self.terminal = on;
        self
    }

    /// How long after Esc asks the agent to cancel a turn Cornacai says
    /// the agent has not stopped, and offers to restart it. The turn stays
    /// open: only the agent's answer ends it.
    pub fn cancel_grace(mut self, grace: Duration) -> Options {
        self.cancel_grace = grace;
        self
    }

    /// For [`Launch::Replay`]: what the next restart (Ctrl+R) replays, one
    /// recording per restart, in order. A command is started again as it
    /// was.
    pub fn then_replay(mut self, transcript: Transcript) -> Options {
        self.replays.push(transcript);
        self
    }

    /// Keep the sessions opened in the file at `path` (its format is
    /// [`docs/formats/cornacai-sessions.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/cornacai-sessions/)), so one can be reopened
    /// (Ctrl+O). By default nothing is kept.
    pub fn session_file(mut self, path: impl Into<PathBuf>) -> Options {
        self.store = Some(SessionStore::new(path));
        self
    }

    /// Keep each session's conversation, and the prompts typed in the
    /// workspace, on disk beside the [session file](Self::session_file)
    /// (off by default: nothing of a conversation is written). Kept, a
    /// session reopened with an agent that cannot replay it shows
    /// Cornacai's own record of it, and the prompt's history outlasts the
    /// run. It does nothing without a session file.
    ///
    /// ```
    /// use cornacai::{Launch, Options};
    ///
    /// let options = Options::new(Launch::command(["agent"]), "/home/me/project")
    ///     .session_file("/home/me/.local/state/cornacai/sessions.jsonl")
    ///     .keep_conversations(true);
    /// assert!(format!("{options:?}").contains("keep_conversations: true"));
    /// ```
    pub fn keep_conversations(mut self, on: bool) -> Options {
        self.keep = on;
        self
    }

    /// Run the agent's `terminal` sign-in methods with `command` and their
    /// arguments, given the terminal (`None`: offer none, and the agent
    /// leaves those methods out). The agent's launch command by default.
    pub fn sign_in_command(mut self, command: Option<Vec<String>>) -> Options {
        self.sign_in_command = command;
        self
    }

    /// Reopen session `id` at the start (`session/load`), instead of
    /// opening a new one, when the agent offers it.
    pub fn resume(mut self, id: impl Into<String>) -> Options {
        self.resume = Some(id.into());
        self
    }

    /// Run the agent's `terminal/*` commands on a PTY each (colour,
    /// programs that want a terminal) when `on`, falling back to pipes for
    /// a command whose PTY cannot be opened. Off by default: pipes.
    pub fn pty(mut self, on: bool) -> Options {
        self.pty = on;
        self
    }

    /// A shell pane (Ctrl+T) running `command` on a PTY
    /// ([`rich_embed::LocalPty`]), started in the workspace, with
    /// Cornacai's environment.
    pub fn shell_command(mut self, command: Vec<String>) -> Options {
        let cwd = self.cwd.clone();
        self.shell = Some(Box::new(move || {
            rich_embed::terminal(rich_embed::Command::from(command).cwd(cwd))
        }));
        self
    }

    /// A shell pane built by `pane` (a [`rich_embed::terminal_with`] over
    /// any host), on the app's thread.
    pub fn shell_pane(mut self, pane: impl FnOnce() -> TerminalPane + 'static) -> Options {
        self.shell = Some(Box::new(pane));
        self
    }

    /// Notices the first tab shows at the start (console markup): the
    /// binary's warnings about its configuration.
    pub(crate) fn notices(mut self, notices: Vec<String>) -> Options {
        self.notices = notices;
        self
    }

    fn capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::none()
            .read_files(self.read)
            .write_files(self.write)
            .terminals(self.terminal)
            .terminal_sign_in(self.sign_in_command.is_some())
    }
}

/// How the agent is started, again on each restart.
enum Relaunch {
    Command(Vec<String>),
    /// Each start takes the next recording.
    Replays {
        transcripts: VecDeque<Transcript>,
        timeout: Option<Duration>,
    },
}

/// Whether Cornacai is connected to its agent: the app's word for the
/// connection, shared by every tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// Starting the agent and initialising.
    Starting,
    /// Initialised: prompts can be sent.
    Ready,
    /// The agent is gone, or never started; why, in words (markup).
    Lost(String),
    /// Stopping the agent to start it again.
    Restarting,
}

/// What the app and the threads that talk to the agent share.
///
/// The connection can be replaced (Ctrl+R): each one is a *runtime*,
/// numbered by `generation`. Whatever a runtime's threads hand back to the
/// app (updates, a turn's end, a prompt to show, a session opened) carries
/// its number, and is dropped once a newer runtime has replaced it.
pub(crate) struct Hub {
    connection: Mutex<Option<Arc<Connection>>>,
    /// The current runtime's number; changed on the app's thread only.
    generation: AtomicU64,
    /// Turns are numbered across the app.
    turns: AtomicU64,
    launch: Mutex<Relaunch>,
    capabilities: ClientCapabilities,
    pty: bool,
    cancel_grace: Duration,
    /// Every fake agent replayed, the current one last.
    fake: Mutex<Vec<FakeAgent>>,
    cwd: PathBuf,
    /// The agent as the session store names it: its launch command.
    agent_key: String,
    store: Option<SessionStore>,
    /// Held while the store is read and written: the connecting thread,
    /// the prompts' and the reader's change it.
    store_lock: Mutex<()>,
    /// The turns whose prompt has not been written to the agent yet (it
    /// goes from a thread of its own), each with whether a cancel was
    /// asked meanwhile: that cancel is sent right after the prompt, as a
    /// cancel that reached the agent first would cancel nothing.
    unsent: Mutex<HashMap<u64, bool>>,
    /// The sign-in methods `initialize` advertised.
    auth_methods: Mutex<Vec<AuthMethod>>,
    /// What a `terminal` sign-in method runs (`Options::sign_in_command`).
    sign_in_command: Option<Vec<String>>,
    /// Whether the agent offers `session/load`.
    can_load: AtomicBool,
    /// The agent's last lines on stderr, for a start-up that fails.
    agent_said: Mutex<std::collections::VecDeque<String>>,
    /// Whether the agent has answered `initialize`.
    answered: AtomicBool,
    /// Where the prompts typed in this workspace are kept, when
    /// conversations are: beside the session store.
    history: Option<PathBuf>,
    /// Whether conversations are kept on disk
    /// ([`Options::keep_conversations`]).
    keep: bool,
    /// What the host program asked for.
    host: Mutex<Host>,
}

/// What a host program asked for ([`Options::first_prompt`],
/// [`Options::start_mode`], [`Options::on_turn_end`]), and where that
/// stands.
struct Host {
    /// The first prompt, until it is sent: taken as it goes, so it goes
    /// once.
    first: Option<String>,
    /// The mode the first session starts in.
    mode: Option<String>,
    /// The starting mode could not be set: nothing of the host's is sent.
    blocked: bool,
    on_turn_end: Option<OnTurnEnd>,
}

/// The tab a host's first prompt and starting mode are for: the first.
const HOST_TAB: u64 = 0;

/// The most of the agent's stderr lines kept, and quoted by a failure.
const SAID_LINES: usize = 40;
const SAID_QUOTED: usize = 4;

/// The lines of the agent's stderr worth quoting: from its last line that
/// starts with "Error:" (the message, not the stack dump after it), else
/// its last few.
fn quoted_lines<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let start = lines
        .iter()
        .rposition(|l| l.to_ascii_lowercase().starts_with("error:"))
        .unwrap_or(lines.len().saturating_sub(SAID_QUOTED));
    lines[start..].iter().take(SAID_QUOTED).copied().collect()
}

/// How long the agent has to answer `initialize` before the user is told.
const ANSWER_WAIT: Duration = Duration::from_secs(20);

impl Hub {
    /// The current runtime's number.
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Whether runtime `generation` is the current one.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        self.generation() == generation
    }

    /// Runtime `generation`'s connection, while it is the current one.
    pub(crate) fn connection_at(&self, generation: u64) -> Option<Arc<Connection>> {
        let connection = self.connection.lock().unwrap_or_else(|e| e.into_inner());
        if !self.is_current(generation) {
            return None;
        }
        connection.clone()
    }

    /// The current runtime's number and connection.
    fn current(&self) -> Option<(u64, Arc<Connection>)> {
        let generation = self.generation();
        Some((generation, self.connection_at(generation)?))
    }

    /// Keeps `line`, from the agent's stderr, among its last few.
    pub(crate) fn agent_said(&self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let mut said = self.agent_said.lock().unwrap_or_else(|e| e.into_inner());
        if said.len() == SAID_LINES {
            said.pop_front();
        }
        said.push_back(line.to_string());
    }

    /// `what`, followed by what the agent last said on stderr, if anything.
    pub(crate) fn with_agent_said(&self, what: String) -> String {
        let said = self.agent_said.lock().unwrap_or_else(|e| e.into_inner());
        if said.is_empty() {
            return what;
        }
        let lines: Vec<&str> = said.iter().map(String::as_str).collect();
        let quoted: Vec<String> = quoted_lines(&lines)
            .iter()
            .map(|l| format!("  {}", clean(l)))
            .collect();
        format!("{what}\nThe agent said:\n{}", quoted.join("\n"))
    }
    /// Notes in the store that session `id` was used now; `fallback` is
    /// its title when it has none yet.
    fn touch(&self, id: &SessionId, fallback: Option<&str>) {
        let Some(store) = &self.store else {
            return;
        };
        let _held = self.store_lock.lock().unwrap_or_else(|e| e.into_inner());
        let kept = store.get(&self.agent_key, id.as_str());
        let title = match kept {
            Some(kept) if !kept.title.is_empty() => kept.title,
            _ => fallback.map(title_from).unwrap_or_default(),
        };
        let _ = store.remember(StoredSession::new(
            id.as_str(),
            self.agent_key.clone(),
            self.cwd.clone(),
            title,
            now(),
        ));
    }

    /// The agent gave session `id` a title.
    pub(crate) fn retitle(&self, id: &SessionId, title: &str) {
        let Some(store) = &self.store else {
            return;
        };
        let _held = self.store_lock.lock().unwrap_or_else(|e| e.into_inner());
        let title = title_from(title);
        let _ = match store.get(&self.agent_key, id.as_str()) {
            Some(_) => store.retitle(&self.agent_key, id.as_str(), &title),
            // Before `session/new`'s answer was noted.
            None => store.remember(StoredSession::new(
                id.as_str(),
                self.agent_key.clone(),
                self.cwd.clone(),
                title,
                now(),
            )),
        };
    }

    /// The history of the prompts typed in this workspace, shared by its
    /// tabs: kept in a file when conversations are, else for this run.
    fn history(&self) -> rich_intuituive::complete::InputHistory {
        match &self.history {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                rich_intuituive::complete::history_file(path).limit(500)
            }
            None => "cornacai.prompt".into(),
        }
    }

    fn stored(&self) -> Vec<StoredSession> {
        self.store
            .as_ref()
            .map(|store| store.sessions_of(&self.agent_key, &self.cwd))
            .unwrap_or_default()
    }
}

/// Keeps `s`'s conversation beside the session store, when conversations
/// are kept ([`Options::keep_conversations`]), so the session can be shown
/// again after Cornacai quits, whether or not the agent can replay it.
/// Nothing without a store, or before the session has an id.
fn keep_conversation(hub: &Hub, s: Session) {
    if !hub.keep {
        return;
    }
    let Some(store) = &hub.store else {
        return;
    };
    let Some(id) = s.id.get_untracked().or_else(|| s.previous.get_untracked()) else {
        return;
    };
    let entries: Vec<Kept> = s.entries.with_untracked(|entries| {
        entries
            .iter()
            .filter_map(|entry| {
                let (kind, text) = match entry {
                    Entry::User { text, .. } => ("user", text.clone()),
                    Entry::Agent { doc, .. } => ("agent", doc.get_untracked()),
                    Entry::Thought { doc, .. } => ("thought", doc.get_untracked()),
                    Entry::Tool { call, .. } => (
                        "tool",
                        call.with_untracked(|c| {
                            let cwd = hub.cwd.clone();
                            format!("{} {}", tool_verb(&c.kind), tool_target(c, &cwd))
                        }),
                    ),
                    Entry::Notice(_) | Entry::Reads(_) | Entry::Kept(_) => return None,
                };
                Some(Kept {
                    kind: kind.to_string(),
                    text,
                })
            })
            .collect()
    });
    let _held = hub.store_lock.lock().unwrap_or_else(|e| e.into_inner());
    let _ = store.keep_conversation(&hub.agent_key, id.as_str(), &entries);
}

/// Fills `s` with the conversation Cornacai kept for session `id`, when
/// it kept one: shown as it was, marked as a record the agent does not
/// hold. Whether anything was shown.
fn show_kept(hub: &Hub, s: Session, id: &str) -> bool {
    let Some(store) = &hub.store else {
        return false;
    };
    let kept = store.conversation(&hub.agent_key, id);
    if kept.is_empty() {
        return false;
    }
    for entry in kept {
        let text = clean(&entry.text);
        s.push(match entry.kind.as_str() {
            "user" => Entry::User {
                text,
                mentions: Vec::new(),
                host: false,
            },
            "agent" => Entry::Agent {
                message_id: None,
                doc: signal(text),
            },
            "thought" => Entry::Thought {
                message_id: None,
                doc: signal(text),
                open: signal(false),
            },
            _ => Entry::Kept(text),
        });
    }
    s.notice(
        "[warning]Shown from Cornacai's own record of this session.[/] The agent starts a new \
         session below it, and does not remember what is above.",
    );
    true
}

/// A title for the store: the first line of `text`, at most 60
/// characters, cleaned.
fn title_from(text: &str) -> String {
    let line = clean(text.lines().find(|l| !l.trim().is_empty()).unwrap_or(""));
    let line = line.trim();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// A handle on a running [`app`]: what it returns beside the app. Holding
/// it keeps nothing running; the app and its agent stop when the app is
/// dropped or quits. The helpers that read a replay's outcome through it
/// are for this crate's tests, outside SemVer.
#[derive(Clone)]
pub struct Handle {
    hub: Arc<Hub>,
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handle")
            .field("cwd", &self.hub.cwd)
            .field("generation", &self.hub.generation())
            .finish_non_exhaustive()
    }
}

impl Handle {
    /// The current connection, once the agent has started.
    pub(crate) fn connection(&self) -> Option<Arc<Connection>> {
        self.hub.current().map(|(_, connection)| connection)
    }

    /// For [`Launch::Replay`]: waits for every transcript replayed so far
    /// (the first, then each restart's) to end, and says whether every
    /// step of each replayed: the first failure, if any (once; `None`
    /// after, or for a command).
    pub(crate) fn finish_replay(&self) -> Option<Result<(), ReplayError>> {
        let fakes = std::mem::take(&mut *self.hub.fake.lock().ok()?);
        if fakes.is_empty() {
            return None;
        }
        Some(fakes.into_iter().try_for_each(FakeAgent::finish))
    }

    /// For [`Launch::Replay`]: whether every transcript replayed so far
    /// has ended.
    pub(crate) fn replay_finished(&self) -> bool {
        self.hub
            .fake
            .lock()
            .map(|f| f.iter().all(FakeAgent::is_finished))
            .unwrap_or(true)
    }
}

/// The app's state: every field is a signal, so it is `Copy` and travels
/// to the connection's threads inside [`Proxy`] closures, which run back
/// on the app's thread.
#[derive(Clone, Copy)]
pub(crate) struct Ui {
    pub sessions: Signal<Vec<Session>>,
    pub active: Signal<usize>,
    pub agent: Signal<String>,
    pub logs: Signal<Vec<String>>,
    /// Updates for a session whose id has not come back yet, each with its
    /// size as JSON.
    pub orphans: Signal<Vec<(usize, SessionNotification)>>,
    pub shell_open: Signal<bool>,
    /// Whether the open shell pane takes the whole screen.
    pub shell_zoom: Signal<bool>,
    /// The shell pane's share of the width, in percent.
    pub shell_share: Signal<u16>,
    /// The connection to the agent, as every tab shows it.
    pub link: Signal<Link>,
    pub next_key: Signal<u64>,
}

/// The most agent log lines kept.
const LOG_LINES: usize = 500;

impl Ui {
    fn new() -> Ui {
        Ui {
            sessions: signal(vec![Session::new(0)]),
            active: signal(0),
            agent: signal("starting the agent…".to_string()),
            logs: signal(Vec::new()),
            orphans: signal(Vec::new()),
            shell_open: signal(false),
            shell_zoom: signal(false),
            shell_share: signal(50),
            link: signal(Link::Starting),
            next_key: signal(1),
        }
    }

    fn session(&self, id: &SessionId) -> Option<Session> {
        self.sessions.with_untracked(|sessions| {
            sessions
                .iter()
                .find(|s| s.id.with_untracked(|i| i.as_ref() == Some(id)))
                .copied()
        })
    }

    fn current(&self) -> Session {
        let at = self.active.get_untracked();
        self.sessions
            .with_untracked(|sessions| sessions[at.min(sessions.len() - 1)])
    }

    /// Apply a `session/update` to its session. A session reopened after
    /// a restart shows its conversation already: the agent's replay of it
    /// is not shown again.
    pub fn route(&self, notification: SessionNotification) {
        match self.session(&notification.session_id) {
            Some(session) if session.restoring.get_untracked() => {}
            Some(session) => session.apply(notification.update),
            None => {
                let size = json_size(&notification);
                let (waiting, bytes) = self
                    .orphans
                    .with_untracked(|o| (o.len(), o.iter().map(|(size, _)| size).sum::<usize>()));
                if waiting >= MAX_ORPHANS || bytes.saturating_add(size) > ORPHAN_BYTES {
                    self.log(format!(
                        "dropped an update for session {}: {waiting} are waiting for sessions \
                         not open yet",
                        clean(notification.session_id.as_str())
                    ));
                } else {
                    self.orphans.update(|o| o.push((size, notification)));
                }
            }
        }
    }

    fn all(&self) -> Vec<Session> {
        self.sessions.get_untracked()
    }

    /// Ends `s`'s turn here, whatever the agent does after: for a turn
    /// whose runtime is gone. Its number moves on, so the old turn's end,
    /// if it comes, finds nothing to end.
    fn abandon_turn(&self, s: Session) -> bool {
        let running = s.turn.get_untracked() != Turn::Idle;
        s.stop_open_calls("the agent stopped");
        s.turn.set(Turn::Idle);
        s.turn_id.update(|t| *t += 1);
        s.busy.set(false);
        s.replaying.set(false);
        s.restoring.set(false);
        running
    }

    /// The agent withdrew its request `asking` (`$/cancel_request`): the
    /// prompt answering it no longer asks anything.
    pub fn withdraw(&self, generation: u64, asking: &str) {
        invalidate_dialogs(
            |d| d.generation == generation && d.request == asking,
            "the agent withdrew the request",
        );
    }

    /// The agent of runtime `generation` has gone: every tab says so, a
    /// running turn ends as interrupted (what the agent finished is not
    /// known, and nothing is sent again), and every prompt still open for
    /// it no longer asks anything. Once per runtime; nothing for a runtime
    /// already replaced.
    pub fn lost(&self, hub: &Arc<Hub>, proxy: &Proxy, generation: u64, why: String) {
        if !hub.is_current(generation) || matches!(self.link.get_untracked(), Link::Lost(_)) {
            return;
        }
        self.link.set(Link::Lost(why.clone()));
        invalidate_dialogs(|d| d.generation == generation, "the agent disconnected");
        for s in self.all() {
            s.pause_queue("the agent disconnected");
            let running = self.abandon_turn(s);
            let what = if running {
                "The agent disconnected during this turn"
            } else {
                "The agent disconnected"
            };
            let during = if what.ends_with("turn") {
                " What it finished is not known, and nothing is sent again."
            } else {
                ""
            };
            s.notice(format!(
                "[error]{what}:[/] {}.{during} [b]Ctrl+R[/] restarts it; this conversation and \
                 your draft stay.",
                markup(&why)
            ));
            if running {
                host_turn_end(hub, proxy, s, Ended::AgentGone(why.clone()));
            }
        }
    }

    pub fn log(&self, line: String) {
        self.logs.update(|logs| {
            logs.push(line);
            if logs.len() > LOG_LINES {
                logs.drain(..logs.len() - LOG_LINES);
            }
        });
    }

    pub fn notice(&self, session: &SessionId, markup: String) {
        if let Some(session) = self.session(session) {
            session.notice(markup);
        }
    }

    pub fn terminal_output(&self, session: &SessionId, terminal: &str, output: String, cut: bool) {
        if let Some(session) = self.session(session) {
            session
                .terminals
                .update(|t| drop(t.insert(terminal.to_string(), clean(&output))));
            if cut && !session.cut.with_untracked(|c| c.contains(terminal)) {
                session.cut.update(|c| {
                    c.insert(terminal.to_string());
                });
            }
        }
    }

    /// `session/new` answered for `session`.
    fn session_ready(&self, session: Session, response: NewSessionResponse) {
        let id = response.session_id;
        session.id.set(Some(id.clone()));
        if let Some(modes) = response.modes {
            session.set_modes(modes);
        }
        let mine: Vec<SessionNotification> = self.orphans.with_untracked(|o| {
            o.iter()
                .map(|(_, n)| n)
                .filter(|n| n.session_id == id)
                .cloned()
                .collect()
        });
        if !mine.is_empty() {
            self.orphans
                .update(|o| o.retain(|(_, n)| n.session_id != id));
            for notification in mine {
                session.apply(notification.update);
            }
        }
    }

    /// A permission prompt. It leads with what will happen, in words (the
    /// change and its size, the command and where it runs), then why, in
    /// the agent's own last words, then one button per option with what
    /// it means; the technical detail (the title, paths, the command in
    /// full) comes last, dimmed. A request carrying a diff shows it, to be
    /// accepted or rejected whole; a mode switch carrying a plan shows the
    /// plan.
    pub fn ask_permission(
        &self,
        cx: &mut Ctx,
        generation: u64,
        asking: String,
        request: RequestPermissionRequest,
        tx: Sender<RequestPermissionResponse>,
    ) {
        let session = self.session(&request.session_id);
        if let Some(session) = session {
            session.update_tool(&request.tool_call);
            let id = request.tool_call.tool_call_id.0.clone();
            session.asks.update(|a| {
                a.asked.insert(id);
            });
        }
        let call = session
            .and_then(|s| s.tool(&request.tool_call.tool_call_id.0))
            .map(|c| c.get_untracked())
            .unwrap_or_else(|| ToolCall::from_update(&request.tool_call));
        let answer = Rc::new(RefCell::new(Some(tx)));
        let asked = request.tool_call.tool_call_id.0.clone();
        if let Some(session) = session {
            let asked = asked.clone();
            session.asking.update(|a| {
                a.insert(asked);
            });
        }
        let (dialog, gone) = open_dialog(
            generation,
            &request.session_id,
            &asking,
            &answer,
            move || {
                if let Some(session) = session {
                    session.asking.update(|a| {
                        a.remove(&asked);
                    });
                }
            },
        );
        let options = request.options.clone();
        let cwd = self.cwd_of();
        let title = session.map(|s| s.title.get_untracked()).unwrap_or_default();
        let mode = session.and_then(|s| {
            s.mode.get_untracked().map(|id| {
                s.modes
                    .with_untracked(|m| crate::session::mode_name(m, &id))
            })
        });
        let intent = ask::intent(&call, &cwd, mode.as_deref());
        let reason = ask::reason(session, &call);
        let changes: Vec<rich_acp::Diff> = call
            .content
            .iter()
            .filter_map(|c| match c {
                ToolCallContent::Diff(diff) => Some(diff.clone()),
                _ => None,
            })
            .collect();
        let plan = match call.kind {
            ToolKind::SwitchMode => ask::plan_text(&call),
            _ => None,
        };
        let change = !changes.is_empty();
        // The files it names that decide what runs, by the name the agent
        // gives and by where the path leads.
        let mut controls: Vec<String> = Vec::new();
        if !matches!(call.kind, ToolKind::Read | ToolKind::Search) || change {
            let named = changes.iter().map(|d| d.path.as_path());
            for path in named.chain(call.locations.iter().map(|l| l.path.as_path())) {
                let shown = display(path, &cwd);
                if controls_what_runs(path, &cwd) && !controls.contains(&shown) {
                    controls.push(shown);
                }
            }
        }
        let fills = change || plan.is_some();
        // A command is shown whatever else the call carries, and so is any
        // of its input the rest of the prompt does not show.
        let command = command_of(&call, &cwd);
        let rest = ask::rest_of_input(&call, &cwd);
        let height = if change {
            // As tall as the change needs, and no taller than leaves the
            // prompt box below it clear.
            let rows: usize = changes
                .iter()
                .map(|d| diff_rows(d.old_text.as_deref().unwrap_or(""), &d.new_text) + 2)
                .sum();
            let text = [command.as_ref().map(|c| &c.0), rest.as_ref()];
            let text: usize = text
                .into_iter()
                .flatten()
                .map(|t| t.lines().count() + 3)
                .sum();
            prompt::height(rows + text + options.len() + 9)
        } else if plan.is_some() {
            prompt::height(usize::MAX)
        } else {
            Size::Auto
        };
        let width = prompt::width(if change { 140 } else { 96 });
        let several = self.sessions.with_untracked(Vec::len) > 1;
        cx.modal_with(width, height, prompt::modal(), move || {
            let mut choices =
                prompt::permission_choices(&options, |kind| ask::meaning(kind, change));
            // An agent that offers no way to refuse: Esc and the choice
            // with the focus answer nothing.
            if choices.iter().all(|c| c.grants) {
                choices.push(Choice::safe(
                    "n",
                    "Answer nothing",
                    "the request ends unanswered; the agent decides what that means",
                ));
            }
            let pick = {
                let answer = answer.clone();
                let options = options.clone();
                let kind = call.kind.clone();
                move |cx: &mut Ctx, choice: Option<usize>| {
                    if gone.get_untracked().is_some() {
                        return cx.pop();
                    }
                    close_dialog(dialog);
                    let response = match choice.and_then(|i| options.get(i)) {
                        Some(option) => {
                            if let Some(session) = session
                                && option.kind == PermissionOptionKind::AllowAlways
                            {
                                let chosen = (kind.clone(), option.name.clone());
                                session.asks.update(|a| a.always.push(chosen));
                            }
                            RequestPermissionResponse::selected(option.option_id.clone())
                        }
                        None => RequestPermissionResponse::cancelled(),
                    };
                    if let Some(tx) = answer.borrow_mut().take() {
                        let _ = tx.send(response);
                    }
                    cx.pop();
                }
            };
            let mut parts = Vec::new();
            if several {
                parts.push(label(format!("[muted]In the tab[/] {}", markup(&title))).auto());
            }
            // A command: where it runs, then the command itself, set apart
            // as a block.
            if let Some((line, dir)) = &command {
                parts.push(label(format!("[muted]In[/] {}", markup(dir))).auto());
                parts.push(command_block(line));
            }
            if command.is_none() || change {
                parts.push(label(format!("[b]{intent}[/]")).auto());
                parts.push(gap());
            }
            if let Some(reason) = &reason {
                let quoted: Vec<String> = reason
                    .lines()
                    .map(|l| format!("[muted]│[/] [i]{}[/]", markup(l)))
                    .collect();
                parts.push(
                    label(format!(
                        "[muted]Why, in the agent's words:[/]\n{}",
                        quoted.join("\n")
                    ))
                    .auto(),
                );
                parts.push(gap());
            }
            for diff in &changes {
                // The file as it is, when it is in the workspace: what the
                // change is made to, whatever the agent says it holds.
                let (old, differs) = on_disk(diff, &cwd);
                parts.push(
                    label(format!(
                        "[b]{}[/]{}",
                        markup(&display(&diff.path, &cwd)),
                        where_it_is(&diff.path, &cwd)
                    ))
                    .auto(),
                );
                if let Some(differs) = differs {
                    parts.push(label(format!("[b][warning]{differs}[/][/]")).auto());
                }
                parts.push(prompt::at_least(
                    DIFF_ROWS,
                    diff_view_with(
                        signal(old),
                        signal(diff.new_text.clone()),
                        DiffOptions::new()
                            .context(3)
                            .cursor(signal(Some(0)))
                            .step_keys("]", "[")
                            .reveal_with(reveal_line),
                    ),
                ));
            }
            if let Some(plan) = &plan {
                parts.push(label("[b]The plan[/] [muted](the agent's words)[/]").auto());
                parts.push(prompt::at_least(
                    DIFF_ROWS,
                    scroll(
                        markdown(signal(plan.clone()))
                            .source_filter(crate::links::safe_links)
                            .auto(),
                    ),
                ));
            }
            // The technical detail, dimmed: the agent's own title, the
            // paths and the command in full.
            let mut detail = Vec::new();
            // The agent's own title, unless it is the command already shown.
            if command
                .as_ref()
                .is_none_or(|(line, _)| *line != clean(&call.title))
            {
                detail.push(
                    label(format!(
                        "\u{201c}{}\u{201d} (the agent's words)",
                        markup(&call.title)
                    ))
                    .auto(),
                );
            }
            detail.extend(describe(&call, &cwd, command.is_none()).map(Node::auto));
            // A change shows its files and its diff: the detail would only
            // take the diff's rows.
            if !detail.is_empty() && !change {
                parts.push(column(detail).auto().style("muted"));
            }
            if let Some(rest) = &rest {
                parts.push(label(format!("[muted]Its input:[/] {}", markup(rest))).auto());
            }
            // Beside the options, where a long change cannot push it away.
            let mut foot = Vec::new();
            if !controls.is_empty() {
                foot.push(
                    label(format!(
                        "[b][error]⚠ These files control what runs (hooks, settings):[/][/] {}",
                        markup(&some_of(&controls))
                    ))
                    .auto(),
                );
            }
            let more_keys = if change {
                format!(
                    "{}   {}",
                    prompt::key_hint("tab", "the diff"),
                    prompt::key_hint("\\[ ]", "its hunks")
                )
            } else if plan.is_some() {
                prompt::key_hint("tab", "the plan")
            } else {
                String::new()
            };
            let panel = if change && command.is_some() {
                format!(
                    "The agent wants to run a command and change {}",
                    files_word(changes.len())
                )
            } else if change {
                format!("The agent wants to change {}", files_word(changes.len()))
            } else {
                format!("The agent wants to {}", kind_word(&call.kind))
            };
            prompt::prompt(
                Prompt {
                    title: panel,
                    head: Some(gone_line(gone)),
                    body: parts,
                    foot,
                    fills,
                    choices,
                    more_keys,
                },
                pick,
            )
        });
    }

    /// A write to review: the file's text and the agent's, as an
    /// interactive diff whose hunks are accepted or rejected; `y` writes
    /// what was accepted, and only `y`. `written` is where the write lands
    /// (the path with its links resolved). A write too large to review
    /// hunk by hunk is shown as statistics, to accept or reject whole.
    #[allow(clippy::too_many_arguments)]
    pub fn review_write(
        &self,
        cx: &mut Ctx,
        generation: u64,
        asking: String,
        session: &SessionId,
        path: &Path,
        written: &Path,
        old: Option<String>,
        new: String,
        executes: bool,
        tx: Sender<Review>,
    ) {
        let title = self
            .session(session)
            .map(|s| s.title.get_untracked())
            .unwrap_or_default();
        if let Some(s) = self.session(session) {
            let path = path.to_path_buf();
            s.asks.update(|a| {
                a.reviewed.insert(path);
            });
        }
        let cwd = self.cwd_of();
        // Its middle left out when it is long: the warning after it, the diff
        // and the keys stay on screen.
        let shown = |path: &Path| markup(&middle_cut(&display(path, &cwd), REVIEW_PATH));
        let mut shown_path = shown(path);
        if written != path {
            shown_path.push_str(&format!(" [b]→[/] {}", shown(written)));
        }
        let fresh = old.is_none();
        let old = old.unwrap_or_default();
        let whole = old.len() > REVIEW_BYTES || new.len() > REVIEW_BYTES;
        let place = where_it_is(written, &cwd);
        let answer = Rc::new(RefCell::new(Some(tx)));
        let (dialog, gone) = open_dialog(generation, session, &asking, &answer, || {});
        let several = self.sessions.with_untracked(Vec::len) > 1;
        let width = prompt::width(140);
        let height = if whole {
            prompt::height(8)
        } else {
            prompt::height(diff_rows(&old, &new) + 7)
        };
        cx.modal_with(width, height, prompt::modal(), move || {
            let decisions = signal(Vec::<Decision>::new());
            // The first hunk is under the cursor from the start: `a` and
            // `r` decide it at once.
            let cursor = signal(Some(0usize));
            let finish = {
                let answer = answer.clone();
                move |cx: &mut Ctx, review: Review| {
                    if gone.get_untracked().is_some() {
                        return cx.pop();
                    }
                    close_dialog(dialog);
                    if let Some(tx) = answer.borrow_mut().take() {
                        let _ = tx.send(review);
                    }
                    cx.pop();
                }
            };
            let warning = if executes {
                " [b][error]⚠ this file controls what runs (hooks, settings)[/][/]"
            } else {
                ""
            };
            let what = if fresh { "create" } else { "change" };
            let (added, removed) = if whole {
                rough_size(&old, &new)
            } else {
                diff_size(&old, &new)
            };
            let body = if whole {
                let size = |n: usize| format!("{:.1} MiB", n as f64 / (1 << 20) as f64);
                label(format!(
                    "[b][warning]Too large to review line by line[/][/] ({} now, {} after): \
                     {added} lines added, {removed} removed. It is taken or left whole.",
                    size(old.len()),
                    size(new.len())
                ))
                .flex(1)
            } else {
                // Deciding the last hunk writes nothing: `y` does.
                let options = DiffOptions::new()
                    .context(3)
                    .decide(decisions)
                    .cursor(cursor)
                    .hunk_panels(true)
                    // `n` refuses, here as in every prompt.
                    .step_keys("]", "[")
                    .reveal_with(reveal_line);
                diff_view_with(signal(old.clone()), signal(new.clone()), options)
                    .name("review.diff")
                    .autofocus()
                    .flex(1)
            };
            // What `y` would do now, said before it is pressed.
            let same = old == new;
            let outcome = text(move || {
                if whole {
                    return "[b]y[/] writes it whole".to_string();
                }
                if same {
                    return "[muted]The file already holds this text:[/] [b]y[/] writes it as it is"
                        .to_string();
                }
                match decisions.with(|d| review_of(d)) {
                    Tally {
                        accepted: 0,
                        pending: 0,
                        total,
                    } if total > 0 => format!("All {total} rejected: [b]y[/] refuses the write"),
                    Tally { accepted: 0, .. } => {
                        "[muted]Nothing accepted yet:[/] [key_hints.key]a[/] accepts this hunk, \
                         [key_hints.key]A[/] all"
                            .to_string()
                    }
                    Tally {
                        accepted, total, ..
                    } => format!(
                        "[b]y[/] writes {accepted} of {total} {}; the rest stays as it is",
                        if total == 1 { "hunk" } else { "hunks" }
                    ),
                }
            });
            let keys = if whole {
                "[key_hints.key]y[/] [key_hints.desc]write it whole[/]   [key_hints.key]n[/] \
                 [key_hints.desc]or[/] [key_hints.key]esc[/] [key_hints.desc]refuse the write[/]"
            } else {
                "[key_hints.key]\\[ ][/] [key_hints.desc]hunk[/]   [key_hints.key]a[/] \
                 [key_hints.desc]accept[/]   [key_hints.key]r[/] [key_hints.desc]reject[/]   \
                 [key_hints.key]A R[/] [key_hints.desc]all[/]   [key_hints.key]y[/] \
                 [key_hints.desc]write[/]   [key_hints.key]n[/] [key_hints.desc]refuse[/]"
            };
            let mut head = format!("[b]The agent wants to {what}[/] {shown_path}{place}{warning}");
            if several {
                head.push_str(&format!(" [muted]· in the tab {}[/]", markup(&title)));
            }
            let write = {
                let (finish, old, new) = (finish.clone(), old.clone(), new.clone());
                move |cx: &mut Ctx| {
                    if gone.get_untracked().is_some() {
                        return cx.pop();
                    }
                    if whole {
                        return finish(
                            cx,
                            Review::Write {
                                text: new.clone(),
                                accepted: (1, 1),
                            },
                        );
                    }
                    let d = decisions.get_untracked();
                    let tally = review_of(&d);
                    if same {
                        return finish(
                            cx,
                            Review::Write {
                                text: new.clone(),
                                accepted: (0, 0),
                            },
                        );
                    }
                    if tally.accepted > 0 {
                        return finish(
                            cx,
                            Review::Write {
                                text: accepted_text(&old, &new, &d),
                                accepted: (tally.accepted, tally.total),
                            },
                        );
                    }
                    if tally.total > 0 && tally.pending == 0 {
                        // Every hunk was rejected by hand: a refusal.
                        return finish(cx, Review::Reject);
                    }
                    // Nothing accepted, and not everything rejected: ask,
                    // rather than refuse the edit without a word.
                    let (finish, new) = (finish.clone(), new.clone());
                    ask_nothing_accepted(cx, move |cx, choice| match choice {
                        Unaccepted::WriteAll => finish(
                            cx,
                            Review::Write {
                                text: new.clone(),
                                accepted: (1, 1),
                            },
                        ),
                        Unaccepted::Refuse => finish(cx, Review::Reject),
                        Unaccepted::Back => {}
                    });
                }
            };
            column([
                gone_line(gone),
                label(head).auto(),
                body,
                outcome.fixed(1),
                keys_row(keys).fixed(1),
            ])
            .padding(0, 1)
            .panel(&format!("Review the edit · +{added} −{removed}"))
            .on_key("y", write)
            .on_key("n x escape", {
                let finish = finish.clone();
                move |cx| finish(cx, Review::Reject)
            })
        });
    }

    /// A terminal command the agent wants to run: shown in full, run only
    /// if the user says so.
    pub fn ask_command(
        &self,
        cx: &mut Ctx,
        generation: u64,
        asking: String,
        request: CreateTerminalRequest,
        tx: Sender<bool>,
    ) {
        let cwd = self.cwd_of();
        let dir = request
            .cwd
            .as_deref()
            .map(|d| display(d, &cwd))
            .filter(|d| !d.is_empty() && d != ".")
            .unwrap_or_else(|| "the workspace".into());
        let leads = request
            .cwd
            .as_deref()
            .map(|d| where_it_is(d, &cwd))
            .unwrap_or_default();
        // In full: every variable the agent sets, and each argument quoted,
        // so `["rm", "a b"]` and `["rm", "a", "b"]` read differently.
        let line = request.command_line();
        let flagged: Vec<String> = request
            .env
            .iter()
            .filter(|var| changes_what_runs(&var.name))
            .map(|var| var.name.clone())
            .collect();
        let mut warnings = Vec::new();
        if !flagged.is_empty() {
            warnings.push(format!(
                "[b][warning]It sets variables that change which program runs or what it \
                 does:[/][/] {}",
                markup(&some_of(&flagged))
            ));
        }
        // `./build.sh`, `bin/x`: a program in the workspace the agent may
        // have written itself, not one found on `PATH`.
        let program = Path::new(&request.command);
        if !program.is_absolute() && request.command.contains(['/', '\\']) {
            warnings.push(
                "[b][warning]The program is given by a relative path:[/][/] it is a file in the \
                 directory it runs in, not one found on PATH."
                    .to_string(),
            );
        }
        let limit = match request.output_byte_limit {
            Some(bytes) => format!(
                "{} of its output kept (the agent's limit; at most 16 MiB)",
                size_words(bytes)
            ),
            None => "the last 16 MiB of its output kept".to_string(),
        };
        let warning = (!warnings.is_empty()).then(|| warnings.join("\n"));
        let answer = Rc::new(RefCell::new(Some(tx)));
        let (dialog, gone) = open_dialog(generation, &request.session_id, &asking, &answer, || {});
        let several = self.sessions.with_untracked(Vec::len) > 1;
        let title = self
            .session(&request.session_id)
            .map(|s| s.title.get_untracked())
            .unwrap_or_default();
        cx.modal_with(prompt::width(96), Size::Auto, prompt::modal(), move || {
            let say = {
                let answer = answer.clone();
                move |cx: &mut Ctx, choice: Option<usize>| {
                    if gone.get_untracked().is_some() {
                        return cx.pop();
                    }
                    close_dialog(dialog);
                    if let Some(tx) = answer.borrow_mut().take() {
                        let _ = tx.send(choice == Some(0));
                    }
                    cx.pop();
                }
            };
            let mut body = Vec::new();
            if several {
                body.push(label(format!("[muted]In the tab[/] {}", markup(&title))).auto());
            }
            body.push(label(format!("[muted]In[/] {}{leads}", markup(&dir))).auto());
            body.push(command_block(&line));
            let mut foot = Vec::new();
            if let Some(warning) = &warning {
                foot.push(label(warning.clone()).auto());
            }
            foot.push(label(format!("[muted]{}[/]", capitalised(&limit))).auto());
            prompt::prompt(
                Prompt {
                    title: "The agent wants to run a command".to_string(),
                    head: Some(gone_line(gone)),
                    body,
                    foot,
                    fills: false,
                    choices: vec![
                        Choice::grant("y", "Run it", "this once; the agent asks again next time"),
                        Choice::safe("n", "Refuse", "the agent is told, and may try another way"),
                    ],
                    more_keys: String::new(),
                },
                say,
            )
        });
    }

    /// The agent read `path` (`bytes` long) through Cornacai: noted in the
    /// session, a run of reads on one line.
    pub fn note_read(&self, session: &SessionId, path: &Path, bytes: usize) {
        let Some(s) = self.session(session) else {
            return;
        };
        let shown = format!(
            "{} [muted]({})[/]",
            markup(&display(path, &self.cwd_of())),
            size_words(bytes as u64)
        );
        let appended = s
            .entries
            .with_untracked(|e| matches!(e.last(), Some(Entry::Reads(_))));
        if appended {
            s.entries.update(|entries| {
                if let Some(Entry::Reads(reads)) = entries.last_mut() {
                    reads.push(shown);
                }
            });
        } else {
            s.push(Entry::Reads(vec![shown]));
        }
    }

    /// The agent asks to read `path`, whose name usually holds secrets:
    /// read only if the user says so.
    pub fn ask_read(
        &self,
        cx: &mut Ctx,
        generation: u64,
        asking: String,
        session: &SessionId,
        path: &Path,
        tx: Sender<bool>,
    ) {
        let shown = markup(&display(path, &self.cwd_of()));
        let answer = Rc::new(RefCell::new(Some(tx)));
        let (dialog, gone) = open_dialog(generation, session, &asking, &answer, || {});
        cx.modal_with(prompt::width(96), Size::Auto, prompt::modal(), move || {
            let say = {
                let answer = answer.clone();
                move |cx: &mut Ctx, choice: Option<usize>| {
                    if gone.get_untracked().is_some() {
                        return cx.pop();
                    }
                    close_dialog(dialog);
                    if let Some(tx) = answer.borrow_mut().take() {
                        let _ = tx.send(choice == Some(0));
                    }
                    cx.pop();
                }
            };
            prompt::prompt(
                Prompt {
                    title: "The agent wants to read a secret-looking file".to_string(),
                    head: Some(gone_line(gone)),
                    foot: Vec::new(),
                    body: vec![
                        label(format!("[b]Read[/] {shown}")).auto(),
                        label(
                            "[warning]Files of this name usually hold secrets[/] (keys, tokens, \
                             passwords). What it reads goes to the agent, and from it to its \
                             provider.",
                        )
                        .auto(),
                    ],
                    fills: false,
                    choices: vec![
                        Choice::grant("y", "Let it read", "this once"),
                        Choice::safe("n", "Refuse", "the agent is told the read was refused"),
                    ],
                    more_keys: String::new(),
                },
                say,
            )
        });
    }

    /// The workspace, as the sessions use it.
    fn cwd_of(&self) -> PathBuf {
        CWD.with(|cwd| cwd.borrow().clone())
    }
}

/// The terminal's size in columns and rows, subscribing to it.
pub(crate) fn screen_size() -> (u16, u16) {
    VIEWPORT.with(|v| v.get().map_or((0, 0), |v| v.get()))
}

/// The terminal's size in columns and rows, as it is now.
pub(crate) fn screen_size_untracked() -> (u16, u16) {
    VIEWPORT.with(|v| v.get().map_or((0, 0), |v| v.get_untracked()))
}

thread_local! {
    /// The terminal's size, taken once as the view is built: entries are
    /// built, and prompts opened, where the app's scope is not at hand.
    static VIEWPORT: std::cell::Cell<Option<rich_intuituive::Memo<(u16, u16)>>> =
        const { std::cell::Cell::new(None) };
    /// The workspace, on the app's thread (the views and prompts read it).
    static CWD: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    /// The prompts open for the agent, on the app's thread.
    static DIALOGS: RefCell<Vec<OpenDialog>> = const { RefCell::new(Vec::new()) };
    static NEXT_DIALOG: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A prompt the agent is waiting on: a permission, a write to review, a
/// command. When what it asks for no longer applies (the turn was
/// cancelled, the agent went or was restarted), its answer is dropped at
/// once, so the request ends unanswered (refused, or cancelled), and the
/// prompt says why and only closes.
struct OpenDialog {
    id: u64,
    generation: u64,
    session: SessionId,
    /// The JSON-RPC id of the agent's request it answers.
    request: String,
    /// Why it no longer applies, once it does not.
    gone: Signal<Option<String>>,
    /// Drops the answer's sender.
    drop_answer: Box<dyn Fn()>,
    /// Runs once it is answered or no longer applies.
    cleanup: Box<dyn Fn()>,
}

/// Registers a prompt of runtime `generation` for `session`, whose answer
/// `answer` holds: its id, and the signal saying when it no longer
/// applies. `cleanup` runs once it is answered or no longer applies.
fn open_dialog<T: 'static>(
    generation: u64,
    session: &SessionId,
    request: &str,
    answer: &Rc<RefCell<Option<Sender<T>>>>,
    cleanup: impl Fn() + 'static,
) -> (u64, Signal<Option<String>>) {
    let id = NEXT_DIALOG.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let gone = signal(None);
    let held = answer.clone();
    DIALOGS.with(|d| {
        d.borrow_mut().push(OpenDialog {
            id,
            generation,
            session: session.clone(),
            request: request.to_owned(),
            gone,
            drop_answer: Box::new(move || drop(held.borrow_mut().take())),
            cleanup: Box::new(cleanup),
        })
    });
    (id, gone)
}

/// The prompt `id` was answered.
fn close_dialog(id: u64) {
    let closed: Vec<OpenDialog> = DIALOGS.with(|d| {
        let mut all = d.borrow_mut();
        let (closed, kept) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|o| o.id == id);
        *all = kept;
        closed
    });
    for dialog in closed {
        (dialog.cleanup)();
    }
}

/// Every prompt `which` picks no longer applies, `why`.
fn invalidate_dialogs(which: impl Fn(&OpenDialog) -> bool, why: &str) {
    let gone: Vec<OpenDialog> = DIALOGS.with(|d| {
        let mut all = d.borrow_mut();
        let (gone, kept) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|o| which(o));
        *all = kept;
        gone
    });
    for dialog in gone {
        (dialog.drop_answer)();
        (dialog.cleanup)();
        dialog.gone.set(Some(why.to_string()));
    }
}

/// The line a prompt that no longer applies shows at its top.
fn gone_line(gone: Signal<Option<String>>) -> Node {
    text(move || {
        gone.get()
            .map(|why| {
                format!(
                    "[b][error]This no longer asks anything:[/][/] {}. Nothing you choose is sent; \
                     Esc closes it.",
                    markup(&why)
                )
            })
            .unwrap_or_default()
    })
    .auto()
    .shown_when(move || gone.with(Option::is_some))
}

/// Whether an environment variable the agent sets for a command changes
/// which program runs or what it does: the search path, the loaders'
/// preloads and paths, a shell's startup file, Git's settings and hooks,
/// and the interpreters' option variables. Compared in upper case, as
/// Windows does.
fn changes_what_runs(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    const EXACT: &[&str] = &[
        "PATH",
        "BASH_ENV",
        "ENV",
        "ZDOTDIR",
        "IFS",
        "PS4",
        "SHELLOPTS",
        "PROMPT_COMMAND",
        "PYTHONPATH",
        "PYTHONSTARTUP",
        "PYTHONHOME",
        "NODE_PATH",
        "PERL5LIB",
        "PERL5OPT",
        "RUBYLIB",
        "RUBYOPT",
        "PATHEXT",
        "COMSPEC",
    ];
    const PREFIXES: &[&str] = &["LD_", "DYLD_", "GIT_", "PYTHON", "PERL5", "NODE_"];
    EXACT.contains(&name.as_str())
        || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || name.ends_with("_OPTIONS")
        || name.ends_with("_PRELOAD")
}

/// A size in words: `512 B`, `3.2 KiB`, `16.0 MiB`.
fn size_words(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

/// A permission diff's old text as the review shows it: the file on disk
/// when it is in the workspace, with what differs from the agent's claim
/// said in words; else the agent's own `old_text`.
fn on_disk(diff: &rich_acp::Diff, cwd: &Path) -> (String, Option<String>) {
    let claimed = diff.old_text.clone().unwrap_or_default();
    let Ok(workspace) = Workspace::new(cwd) else {
        return (claimed, None);
    };
    let Ok(path) = workspace.check(&diff.path) else {
        return (claimed, None);
    };
    let reading = rich_acp::ReadTextFileRequest::new(SessionId::from(""), &path);
    match rich_acp::fs::read_text_file(&workspace, &reading, &rich_acp::fs::FsOptions::default()) {
        Ok(read) if diff.old_text.as_deref() == Some(read.content.as_str()) => (claimed, None),
        Ok(read) if diff.old_text.is_none() => (
            read.content,
            Some(
                "The agent shows a new file, but the file is on disk: the diff is against it."
                    .to_string(),
            ),
        ),
        Ok(read) => (
            read.content,
            Some(
                "The file on disk differs from what the agent shows: the diff is against the \
                 file."
                    .to_string(),
            ),
        ),
        Err(e) if e.code == rich_acp::RpcError::RESOURCE_NOT_FOUND && diff.old_text.is_some() => (
            String::new(),
            Some("The agent shows a change to a file that is not on disk.".to_string()),
        ),
        Err(_) => (claimed, None),
    }
}

/// The words for a tool's kind, after "The agent wants to".
fn kind_word(kind: &ToolKind) -> &str {
    match kind {
        ToolKind::Read => "read a file",
        ToolKind::Edit => "edit a file",
        ToolKind::Delete => "delete a file",
        ToolKind::Move => "move a file",
        ToolKind::Search => "search",
        ToolKind::Execute => "run a command",
        ToolKind::Think => "think",
        ToolKind::Fetch => "fetch a page",
        ToolKind::SwitchMode => "switch mode",
        _ => "use a tool",
    }
}

/// What a tool call touches, for a prompt: its paths and command in full,
/// hidden characters revealed, and a diff's size; nothing when it names none.
fn describe(call: &ToolCall, cwd: &Path, with_command: bool) -> Option<Node> {
    let mut lines = Vec::new();
    for location in &call.locations {
        let mut line = format!(
            "[muted]file[/] {}{}",
            markup(&display(&location.path, cwd)),
            where_it_is(&location.path, cwd)
        );
        if let Some(n) = location.line {
            line.push_str(&format!("[muted]:{n}[/]"));
        }
        lines.push(line);
    }
    if let Some(command) = ask::command_text(call).filter(|_| with_command) {
        lines.push(format!("[b]$[/] {}", markup(&command)));
    }
    for content in &call.content {
        if let ToolCallContent::Diff(diff) = content {
            let (old, new) = (
                diff.old_text.as_deref().map_or(0, |t| t.lines().count()),
                diff.new_text.lines().count(),
            );
            lines.push(format!(
                "[muted]diff[/] {} [muted]({old} → {new} lines)[/]",
                markup(&display(&diff.path, cwd))
            ));
        }
    }
    (!lines.is_empty()).then(|| label(lines.join("\n")))
}

/// Builds Cornacai: the app to run (or drive), and a handle on its
/// connection. The agent starts on a thread of its own, which then
/// initialises and opens the first session; until it has, the prompt
/// waits.
pub fn app(options: Options) -> (App, Handle) {
    let agent_key = match &options.launch {
        Launch::Command(argv) => argv.join(" "),
        Launch::Replay { .. } => "replay".to_string(),
    };
    let capabilities = options.capabilities();
    let Options {
        launch,
        cwd,
        shell,
        pty,
        resume,
        store,
        keep,
        sign_in_command,
        cancel_grace,
        replays,
        mut notices,
        first_prompt,
        start_mode,
        on_turn_end,
        ..
    } = options;
    if let Some(warning) = wide_workspace(&cwd) {
        notices.insert(0, warning);
    }
    let launch = match launch {
        Launch::Command(argv) => Relaunch::Command(argv),
        Launch::Replay {
            transcript,
            timeout,
        } => Relaunch::Replays {
            transcripts: std::iter::once(transcript).chain(replays).collect(),
            timeout,
        },
    };
    // When conversations are kept, so are the prompts typed in a
    // workspace, beside the store.
    let history = store.as_ref().filter(|_| keep).and_then(|store| {
        let dir = store.path().parent()?.join("history");
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in cwd.to_string_lossy().bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Some(dir.join(format!("{hash:016x}.txt")))
    });
    let hub = Arc::new(Hub {
        connection: Mutex::new(None),
        generation: AtomicU64::new(0),
        turns: AtomicU64::new(0),
        launch: Mutex::new(launch),
        capabilities,
        pty,
        cancel_grace,
        fake: Mutex::new(Vec::new()),
        cwd: cwd.clone(),
        agent_key,
        store,
        store_lock: Mutex::new(()),
        unsent: Mutex::new(HashMap::new()),
        auth_methods: Mutex::new(Vec::new()),
        sign_in_command,
        can_load: AtomicBool::new(false),
        agent_said: Mutex::new(std::collections::VecDeque::new()),
        answered: AtomicBool::new(false),
        history,
        keep,
        host: Mutex::new(Host {
            first: first_prompt,
            mode: start_mode,
            blocked: false,
            on_turn_end,
        }),
    });
    CWD.with(|c| *c.borrow_mut() = cwd);
    let out = Rc::new(RefCell::new(None));
    let built = out.clone();
    let view_hub = hub.clone();
    let app = App::new(move || {
        let ui = Ui::new();
        for notice in &notices {
            ui.current().notice(notice.clone());
        }
        *built.borrow_mut() = Some(ui);
        view(ui, view_hub, shell)
    });
    let ui = out.borrow_mut().take().expect("the view was built");
    let proxy = app.proxy();
    let thread_hub = hub.clone();
    thread::Builder::new()
        .name("cornacai-connect".into())
        .spawn(move || connect(thread_hub, proxy, ui, 0, Begin::First(resume)))
        .expect("a thread to start the agent");
    (app, Handle { hub })
}

/// The warning for a workspace that holds far more than a project: the
/// home directory or the root, where the agent's reads and writes through
/// Cornacai reach every file, dotfiles and keys among them.
fn wide_workspace(cwd: &Path) -> Option<String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .and_then(|h| h.canonicalize().ok());
    let what = if cwd.parent().is_none() {
        "the root of the file system"
    } else if home.as_deref() == Some(cwd) {
        "your home directory"
    } else {
        return None;
    };
    Some(format!(
        "[b][warning]The workspace is {what}:[/][/] the agent's reads and writes through Cornacai \
         reach every file under it, dotfiles and keys among them. Start Cornacai in a \
         project's directory, or give one with --cwd."
    ))
}

/// What a runtime does once the agent has initialised.
enum Begin {
    /// The app's first: open the first session, or reopen this one.
    First(Option<String>),
    /// After a restart: reopen every tab's session.
    Restore,
}

/// Runs `job` on the app's thread, if runtime `generation` is still the
/// current one when it gets there.
fn on_current(hub: &Arc<Hub>, proxy: &Proxy, generation: u64, job: impl FnOnce() + Send + 'static) {
    let hub = Arc::downgrade(hub);
    proxy.run(move || {
        if hub.upgrade().is_some_and(|hub| hub.is_current(generation)) {
            job();
        }
    });
}

/// Start the agent as runtime `generation`, initialise, then open
/// sessions as `begin` says.
fn connect(hub: Arc<Hub>, proxy: Proxy, ui: Ui, generation: u64, begin: Begin) {
    let fail = |proxy: &Proxy, what: String| {
        let what = hub.with_agent_said(what);
        on_current(&hub, proxy, generation, move || {
            ui.agent.set("no agent".into());
            ui.link.set(Link::Lost(what.clone()));
            ui.current().notice(format!(
                "[error]{}[/] [muted]Ctrl+R tries again.[/]",
                markup(&what)
            ));
        });
    };
    let cwd = hub.cwd.clone();
    let workspace = match Workspace::new(&cwd) {
        Ok(workspace) => workspace,
        Err(e) => return fail(&proxy, format!("The workspace {}: {e}", cwd.display())),
    };
    let bridge = Bridge {
        proxy: proxy.clone(),
        ui,
        terminals: AgentTerminals::new(workspace.clone(), hub.pty).runtime(generation),
        workspace,
        hub: Arc::downgrade(&hub),
        generation,
    };
    hub.answered.store(false, Ordering::SeqCst);
    let started = {
        let mut launch = hub.launch.lock().unwrap_or_else(|e| e.into_inner());
        match &mut *launch {
            Relaunch::Command(argv) => match crate::config::agent_command(argv) {
                None => Err("No agent command.".to_string()),
                Some(mut command) => {
                    command.current_dir(&cwd);
                    // No controlling terminal: neither the agent nor what it
                    // runs can draw over the app or read the user's keys.
                    let options = rich_acp::ConnectionOptions::default()
                        .max_message_bytes(MESSAGE_BYTES)
                        .detach(true);
                    Connection::spawn_with(command, bridge, options).map_err(|e| {
                        format!("Starting `{}` failed: {e}", crate::clean::shell_line(argv))
                    })
                }
            },
            Relaunch::Replays {
                transcripts,
                timeout,
            } => match transcripts.pop_front() {
                None => Err("The replay has no recording left to start.".to_string()),
                Some(transcript) => {
                    let transcript = transcript.var("$WORKSPACE", &cwd.display().to_string());
                    let options = rich_acp::replay::ReplayOptions::default().step_timeout(*timeout);
                    rich_acp::replay::connect_with(transcript, bridge, options)
                        .map(|(connection, fake)| {
                            if let Ok(mut fakes) = hub.fake.lock() {
                                fakes.push(fake);
                            }
                            connection
                        })
                        .map_err(|e| format!("The replay failed: {e}"))
                }
            },
        }
    };
    let connection = match started {
        Ok(connection) => Arc::new(connection),
        Err(e) => return fail(&proxy, e),
    };
    connection.set_control_timeout(Some(CONTROL_WAIT));
    {
        let mut slot = hub.connection.lock().unwrap_or_else(|e| e.into_inner());
        if !hub.is_current(generation) {
            // Restarted again meanwhile: this one is not wanted.
            return;
        }
        *slot = Some(connection.clone());
    }
    watch_for_an_answer(&hub, &proxy, ui, generation);
    let init = match connection.initialize(InitializeRequest::new(
        hub.capabilities.clone(),
        Implementation::new("cornacai", env!("CARGO_PKG_VERSION")),
    )) {
        Ok(init) => init,
        Err(e) => {
            hub.answered.store(true, Ordering::SeqCst);
            let e = match e {
                rich_acp::Error::Timeout => format!(
                    "no answer in {} s (it may still be starting)",
                    CONTROL_WAIT.as_secs()
                ),
                e => e.to_string(),
            };
            return fail(&proxy, format!("The agent did not initialise: {e}"));
        }
    };
    hub.answered.store(true, Ordering::SeqCst);
    // Self-reported, so shown, never trusted (the design note, rule 7).
    let name = init
        .agent_info
        .as_ref()
        .map(|info| {
            let name = clean(info.display_name());
            match info.version.as_str() {
                "" => name,
                version => format!("{name} {}", clean(version)),
            }
        })
        .unwrap_or_else(|| "the agent".into());
    *hub.auth_methods.lock().unwrap_or_else(|e| e.into_inner()) = init.auth_methods.clone();
    let can_load = init.agent_capabilities.load_session;
    hub.can_load.store(can_load, Ordering::SeqCst);
    // The tabs to open, and how, read on the app's thread once it is
    // ready.
    let (tx, rx) = std::sync::mpsc::channel();
    let restore = matches!(begin, Begin::Restore);
    on_current(&hub, &proxy, generation, move || {
        ui.agent.set(name);
        ui.link.set(Link::Ready);
        let tabs: Vec<(Session, Option<SessionId>)> = if restore {
            ui.all()
                .into_iter()
                .map(|s| (s, s.previous.get_untracked()))
                .collect()
        } else {
            vec![(ui.current(), None)]
        };
        let _ = tx.send(tabs);
    });
    let Ok(tabs) = rx.recv() else {
        return;
    };
    match begin {
        Begin::First(resume) => {
            let first = tabs[0].0;
            let open = match resume {
                Some(id) if can_load => Open::Load(SessionId::from(id.as_str())),
                Some(_) => {
                    first.notice_from(
                        &proxy,
                        "[warning]This agent cannot reopen a session[/] (it does not offer \
                         session/load): a new one is open instead.",
                    );
                    Open::New
                }
                None => Open::New,
            };
            open_session(&hub, &proxy, ui, generation, first, open);
        }
        Begin::Restore => {
            for (session, previous) in tabs {
                let open = match previous {
                    Some(id) => Open::Restore(id),
                    None => Open::New,
                };
                open_session(&hub, &proxy, ui, generation, session, open);
            }
        }
    }
}

/// Ctrl+R: restart the agent. Asked first while it is connected, as a
/// restart stops it for every tab; at once when it is gone.
fn restart(cx: &mut Ctx, hub: &Arc<Hub>, ui: Ui) {
    match ui.link.get_untracked() {
        Link::Starting | Link::Restarting => {
            ui.current()
                .notice("[muted]The agent is starting; Ctrl+R waits for it.[/]");
        }
        Link::Lost(_) => restart_now(cx, hub, ui),
        Link::Ready => {
            let tabs: Vec<String> = ui
                .all()
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    // Plain text: a confirm's items are.
                    let state = match s.turn.get_untracked() {
                        Turn::Idle if s.busy.get_untracked() => " (opening)",
                        Turn::Idle => "",
                        Turn::Running => " (working: interrupted)",
                        Turn::Cancelling | Turn::Stalled => " (cancelling: interrupted)",
                    };
                    format!("{} {}{state}", i + 1, s.title.get_untracked())
                })
                .collect();
            let reopen = if hub.can_load.load(Ordering::SeqCst) {
                "Each tab's session is reopened (session/load)."
            } else {
                "This agent cannot reopen sessions: each tab goes on in a new session, which \
                 does not remember its conversation."
            };
            let body = format!(
                "This stops the agent and starts it again; {}. A turn running is interrupted, \
                 and nothing is sent again. The conversations and your drafts stay. {reopen}",
                match tabs.len() {
                    1 => "this tab uses it".to_string(),
                    n => format!("all {n} tabs use it"),
                }
            );
            let hub = hub.clone();
            cx.modal_with(prompt::width(96), Size::Auto, prompt::modal(), move || {
                let parts = vec![
                    label(body.clone()).auto(),
                    label(markup(&tabs.join("\n"))).auto(),
                ];
                prompt::prompt(
                    Prompt {
                        title: "Restart the agent?".to_string(),
                        head: None,
                        foot: Vec::new(),
                        body: parts,
                        fills: false,
                        choices: vec![
                            Choice::grant("y", "Restart it", "a running turn is interrupted"),
                            Choice::safe("n", "Keep it running", ""),
                        ],
                        more_keys: String::new(),
                    },
                    move |cx, choice| {
                        cx.pop();
                        if choice == Some(0) {
                            restart_now(cx, &hub, ui);
                        }
                    },
                )
            });
        }
    }
}

/// Replaces the agent: a new runtime, the old one's turns interrupted and
/// its prompts dropped, each tab's session reopened under the new one.
fn restart_now(cx: &mut Ctx, hub: &Arc<Hub>, ui: Ui) {
    let old = hub.generation();
    let generation = old + 1;
    let gone = {
        let mut slot = hub.connection.lock().unwrap_or_else(|e| e.into_inner());
        hub.generation.store(generation, Ordering::SeqCst);
        slot.take()
    };
    let was_lost = matches!(ui.link.get_untracked(), Link::Lost(_));
    ui.link.set(Link::Restarting);
    ui.agent.set("restarting the agent…".into());
    ui.orphans.set(Vec::new());
    invalidate_dialogs(|d| d.generation == old, "the agent was restarted");
    for s in ui.all() {
        s.pause_queue("the agent was restarted");
        if ui.abandon_turn(s) {
            if !was_lost {
                s.notice(
                    "[warning]The agent was restarted during this turn:[/] what it finished is \
                     not known, and nothing is sent again.",
                );
            }
            let why = "the agent was restarted".to_string();
            host_turn_end(hub, &cx.proxy(), s, Ended::AgentGone(why));
        }
        if let Some(id) = s.id.get_untracked() {
            s.previous.set(Some(id));
            s.id.set(None);
        }
    }
    ui.current().notice("[muted]Restarting the agent…[/]");
    let (hub, proxy) = (hub.clone(), cx.proxy());
    thread::spawn(move || {
        // Closing the old agent first: it may hold what the new one needs.
        if let Some(gone) = gone {
            let _ = gone.shutdown(Duration::from_secs(2));
        }
        connect(hub, proxy, ui, generation, Begin::Restore);
    });
}

/// Tells the user, once, when the agent has not answered `initialize`
/// within [`ANSWER_WAIT`], with what it last said on stderr: an agent that
/// never answers otherwise leaves the screen waiting with no word.
fn watch_for_an_answer(hub: &Arc<Hub>, proxy: &Proxy, ui: Ui, generation: u64) {
    let (hub, proxy) = (Arc::downgrade(hub), proxy.clone());
    let _ = thread::Builder::new()
        .name("cornacai-answer-wait".into())
        .spawn(move || {
            let start = Instant::now();
            while start.elapsed() < ANSWER_WAIT {
                thread::sleep(Duration::from_millis(250));
                match hub.upgrade() {
                    Some(hub)
                        if hub.is_current(generation) && !hub.answered.load(Ordering::SeqCst) => {}
                    _ => return,
                }
            }
            let Some(hub) = hub.upgrade() else {
                return;
            };
            let what = hub.with_agent_said(format!(
                "The agent has not answered in {} s. It may still be starting; F2 shows \
                 its log, Ctrl+Q quits.",
                ANSWER_WAIT.as_secs()
            ));
            on_current(&hub, &proxy, generation, move || {
                ui.current()
                    .notice(format!("[warning]{}[/]", markup(&what)))
            });
        });
}

/// How a session tab is opened.
#[derive(Clone)]
enum Open {
    /// `session/new`.
    New,
    /// `session/load`: the agent replays the conversation.
    Load(SessionId),
    /// After a restart: `session/load` when the agent offers it, its
    /// replay not shown (the tab holds the conversation); else a new
    /// session in the same tab, saying the agent will not remember.
    Restore(SessionId),
}

/// What to do again once the user has signed in.
enum Retry {
    Open(Ui, Session, Open),
    /// A turn, by its number.
    Prompt(Session, u64, PromptRequest),
}

impl Retry {
    fn session(&self) -> Session {
        match self {
            Retry::Open(_, session, _) | Retry::Prompt(session, ..) => *session,
        }
    }

    fn run(self, hub: &Arc<Hub>, proxy: &Proxy, generation: u64) {
        match self {
            Retry::Open(ui, session, open) => {
                open_session(hub, proxy, ui, generation, session, open)
            }
            Retry::Prompt(session, turn, request) => {
                run_prompt(hub, proxy, generation, session, turn, request)
            }
        }
    }
}

impl Session {
    /// A notice, from another thread.
    fn notice_from(self, proxy: &Proxy, markup: impl Into<String>) {
        let markup = markup.into();
        proxy.run(move || self.notice(markup));
    }
}

/// Whether `error` is the agent's "authentication required".
fn auth_required(error: &rich_acp::Error) -> bool {
    matches!(error, rich_acp::Error::Rpc(e) if e.is_auth_required())
}

/// Opens `session` as `open` says, on the calling thread, under runtime
/// `generation`: `session/new`, or `session/load`, whose replayed history
/// fills its conversation.
fn open_session(
    hub: &Arc<Hub>,
    proxy: &Proxy,
    ui: Ui,
    generation: u64,
    session: Session,
    open: Open,
) {
    let Some(connection) = hub.connection_at(generation) else {
        return;
    };
    let restored = matches!(open, Open::Restore(_));
    let open = match open {
        Open::Restore(id) if hub.can_load.load(Ordering::SeqCst) => Open::Restore(id),
        Open::Restore(_) => Open::New,
        open => open,
    };
    match open {
        Open::New => {
            let result = connection.new_session(NewSessionRequest::new(hub.cwd.clone()));
            match result {
                Err(e) if auth_required(&e) => {
                    let open = if restored {
                        Open::Restore(session.previous.get_untracked().unwrap_or_default())
                    } else {
                        Open::New
                    };
                    sign_in(hub, proxy, generation, Retry::Open(ui, session, open));
                }
                Ok(response) => {
                    hub.touch(&response.session_id, None);
                    let (weak, again) = (Arc::downgrade(hub), proxy.clone());
                    on_current(hub, proxy, generation, move || {
                        ui.session_ready(session, response);
                        if restored {
                            session.previous.set(None);
                            session.notice(
                                "[warning]Reconnected in a new session:[/] this agent cannot \
                                 reopen sessions (it does not offer session/load), so it does \
                                 not remember the conversation above.",
                            );
                        }
                        // What the host asked for, then what was queued
                        // while it opened: no turn's end comes first to
                        // send it.
                        if let Some(hub) = weak.upgrade() {
                            host_begin(&hub, &again, session);
                        }
                    });
                }
                Err(e) => {
                    let what = markup(&hub.with_agent_said(control_error(&e)));
                    on_current(hub, proxy, generation, move || {
                        session.notice(format!("[error]The session did not open:[/] {what}"))
                    });
                }
            }
        }
        Open::Load(id) | Open::Restore(id) => {
            // The history arrives as updates before the answer: the tab
            // takes the id first, so they land in it.
            let title = hub
                .stored()
                .into_iter()
                .find(|s| s.id == id.as_str())
                .map(|s| s.title)
                .filter(|t| !t.is_empty());
            let shown = id.clone();
            let ready = {
                let (tx, rx) = std::sync::mpsc::channel();
                on_current(hub, proxy, generation, move || {
                    session.id.set(Some(shown));
                    session.busy.set(true);
                    session.replaying.set(true);
                    session.restoring.set(restored);
                    if let Some(title) = title.filter(|_| !restored) {
                        session.title.set(title);
                    }
                    let _ = tx.send(());
                });
                rx.recv().is_ok()
            };
            if !ready {
                return;
            }
            let request = LoadSessionRequest::new(id.clone(), hub.cwd.clone());
            match connection.load_session(request) {
                Err(e) if auth_required(&e) => {
                    let retry = if restored {
                        Open::Restore(id)
                    } else {
                        Open::Load(id)
                    };
                    let (tx, rx) = std::sync::mpsc::channel();
                    on_current(hub, proxy, generation, move || {
                        session.id.set(None);
                        session.replaying.set(false);
                        session.restoring.set(false);
                        let _ = tx.send(());
                    });
                    if rx.recv().is_ok() {
                        sign_in(hub, proxy, generation, Retry::Open(ui, session, retry));
                    }
                }
                Ok(response) => {
                    hub.touch(&id, None);
                    let (weak, again) = (Arc::downgrade(hub), proxy.clone());
                    on_current(hub, proxy, generation, move || {
                        session.busy.set(false);
                        session.replaying.set(false);
                        session.restoring.set(false);
                        if let Some(modes) = response.modes {
                            session.set_modes(modes);
                        }
                        if restored {
                            session.previous.set(None);
                            session.notice(
                                "[success]Reconnected:[/] the agent reopened this session. What \
                                 it replayed of it is not shown again.",
                            );
                        } else {
                            session.notice(
                                "[muted]Reopened: the conversation so far, as the agent kept it.[/]",
                            );
                        }
                        // The host's, then what was queued, or resumed,
                        // while it reopened: goes now.
                        if let Some(hub) = weak.upgrade() {
                            host_begin(&hub, &again, session);
                        }
                    });
                }
                Err(e) if restored => {
                    // Not reopened: go on in a new session in this tab.
                    let message = markup(&control_error(&e));
                    let (tx, rx) = std::sync::mpsc::channel();
                    on_current(hub, proxy, generation, move || {
                        session.busy.set(false);
                        session.replaying.set(false);
                        session.restoring.set(false);
                        session.id.set(None);
                        session.previous.set(None);
                        session.notice(format!(
                            "[warning]The agent did not reopen this session:[/] {message}. It \
                             goes on in a new one, which does not remember the conversation \
                             above."
                        ));
                        let _ = tx.send(());
                    });
                    if rx.recv().is_ok() {
                        open_session(hub, proxy, ui, generation, session, Open::New);
                    }
                }
                Err(e) => {
                    let message = markup(&control_error(&e));
                    on_current(hub, proxy, generation, move || {
                        session.busy.set(false);
                        session.replaying.set(false);
                        session.id.set(None);
                        session.notice(format!(
                            "[error]The session did not reopen:[/] {message}. Ctrl+N opens a new one."
                        ));
                    });
                }
            }
        }
    }
}

/// A control call's error in words; a timeout says the agent may still
/// be working on it, as nothing proves it stopped.
fn control_error(error: &rich_acp::Error) -> String {
    match error {
        rich_acp::Error::Timeout => format!(
            "the agent did not answer in {} s (it may still be working on it; Ctrl+R restarts \
             it)",
            CONTROL_WAIT.as_secs()
        ),
        error => error.to_string(),
    }
}

/// The agent wants the user signed in: ask which of its methods, then
/// sign in with it and do `retry` again. A method of the `terminal` type
/// runs the agent's own command with its arguments, given the terminal
/// ([`Options::sign_in_command`]); any other calls `authenticate`. With no
/// method Cornacai can use, the user is told how to sign in instead.
fn sign_in(hub: &Arc<Hub>, proxy: &Proxy, generation: u64, retry: Retry) {
    let session = retry.session();
    let turn = match &retry {
        Retry::Prompt(_, turn, _) => Some(*turn),
        Retry::Open(..) => None,
    };
    // Not signed in: the session is idle again, and a turn waiting on it
    // has ended, unsent: the host is told `why`.
    let give_up = |notice: String, why: String| {
        let (hub, proxy) = (hub.clone(), proxy.clone());
        move || {
            let ended = turn.is_some_and(|turn| {
                session.turn_id.get_untracked() == turn
                    && session.turn.get_untracked() != Turn::Idle
            });
            session.busy.set(false);
            session.turn.set(Turn::Idle);
            session.notice(notice);
            if ended {
                host_turn_end(&hub, &proxy, session, Ended::Failed(why));
            }
        }
    };
    let methods = hub
        .auth_methods
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let usable: Vec<AuthMethod> = methods
        .iter()
        .filter(|m| {
            if m.in_terminal() {
                hub.sign_in_command.is_some()
            } else {
                m.kind == rich_acp::AuthMethodKind::Agent
            }
        })
        .cloned()
        .collect();
    let Some(connection) = hub.connection_at(generation) else {
        return;
    };
    if usable.is_empty() {
        let how = how_to_sign_in(hub, &methods);
        let why = "the agent needs a sign-in, and offers none Cornacai can run".to_string();
        on_current(hub, proxy, generation, give_up(how, why));
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let shown = usable.clone();
    let command = hub.sign_in_command.clone();
    if !proxy.run_with(move |cx| ask_sign_in(cx, shown, command, tx)) {
        return;
    }
    let Ok(Some(method)) = rx.recv() else {
        let notice = "[warning]Not signed in.[/] Ctrl+N asks again.".to_string();
        let why = "the agent needs a sign-in, and the person did not sign in".to_string();
        on_current(hub, proxy, generation, give_up(notice, why));
        return;
    };
    let name = markup(&clean(&method.name));
    if method.in_terminal() {
        let Some(argv) = hub.sign_in_command.clone() else {
            return;
        };
        let shown = markup(&crate::clean::shell_line(
            &[argv.clone(), method.args.clone()].concat(),
        ));
        let Some(mut command) = crate::config::agent_command(&[argv, method.args.clone()].concat())
        else {
            return;
        };
        command.current_dir(&hub.cwd);
        let (done, ended) = std::sync::mpsc::channel();
        let ran = proxy.run_with(move |cx| {
            cx.handoff_then(command, move |result, _| {
                let _ = done.send(result);
            });
        });
        if !ran {
            return;
        }
        match ended.recv() {
            Ok(Ok(Some(0))) => {
                session.notice_from(proxy, format!("[success]Signed in[/] with {name}."));
                retry.run(hub, proxy, generation);
            }
            Ok(result) => {
                let why = match result {
                    Ok(Some(code)) => format!("it ended with exit code {code}"),
                    Ok(None) => "it was stopped".to_string(),
                    Err(e) => markup(&e.to_string()),
                };
                let notice = format!(
                    "[error]Signing in with {name} failed:[/] `{shown}`: {why}. Ctrl+N tries again."
                );
                let why = "the agent needs a sign-in, and signing in failed".to_string();
                on_current(hub, proxy, generation, give_up(notice, why));
            }
            Err(_) => {}
        }
        return;
    }
    session.notice_from(proxy, format!("[muted]Signing in with {name}…[/]"));
    match connection.authenticate(method.id.clone()) {
        Ok(_) => {
            session.notice_from(proxy, format!("[success]Signed in[/] with {name}."));
            retry.run(hub, proxy, generation);
        }
        Err(e) => {
            let message = markup(&control_error(&e));
            let notice = format!("[error]Signing in with {name} failed:[/] {message}");
            let why = format!(
                "the agent needs a sign-in, and signing in failed: {}",
                control_error(&e)
            );
            on_current(hub, proxy, generation, give_up(notice, why));
        }
    }
}

/// What to say when the agent wants the user signed in and offers no
/// method Cornacai can run: the methods it named, with what each says,
/// and how the agent signs in by itself when Cornacai knows it.
fn how_to_sign_in(hub: &Hub, methods: &[AuthMethod]) -> String {
    let mut out = String::from("[error]The agent needs you to sign in first.[/]");
    let terminal_only = !methods.is_empty() && methods.iter().all(AuthMethod::in_terminal);
    if methods.is_empty() {
        out.push_str(" It offers no way to sign in from here.");
    } else {
        out.push_str(" It offers:");
        for method in methods {
            out.push_str(&format!("\n  • {}", markup(&clean(&method.name))));
            if let Some(about) = &method.description {
                out.push_str(&format!(" [muted]· {}[/]", markup(&clean(about))));
            }
        }
        if terminal_only {
            out.push_str(
                "\nThese run in a terminal, which Cornacai does only for an agent it starts itself.",
            );
        }
    }
    let argv = hub
        .sign_in_command
        .clone()
        .unwrap_or_else(|| hub.agent_key.split_whitespace().map(String::from).collect());
    let step = crate::config::sign_in_hint(&argv)
        .unwrap_or_else(|| "sign in with the agent's own program in another terminal".to_string());
    out.push_str(&format!(
        "\n[b]1.[/] {}.\n[b]2.[/] Back here, press Ctrl+N to open a session.",
        markup(&clean(&step))
    ));
    out
}

/// The sign-in prompt: one button per method; Esc signs in with none. A
/// method that runs in the terminal shows the exact command it runs, before
/// the terminal is handed over.
fn ask_sign_in(
    cx: &mut Ctx,
    methods: Vec<AuthMethod>,
    command: Option<Vec<String>>,
    tx: Sender<Option<AuthMethod>>,
) {
    let answer = Rc::new(RefCell::new(Some(tx)));
    cx.modal_with(prompt::width(96), Size::Auto, prompt::modal(), move || {
        // Only the first nine methods are offered (keys 1 to 9); the choice
        // after them is "Not now". An index past the offered methods is the
        // refusal, never a tenth method.
        let offered = methods.len().min(SIGN_IN_METHODS_SHOWN);
        let pick = {
            let (answer, methods) = (answer.clone(), methods.clone());
            move |cx: &mut Ctx, choice: Option<usize>| {
                if let Some(tx) = answer.borrow_mut().take() {
                    let _ = tx.send(sign_in_choice(&methods, offered, choice));
                }
                cx.pop();
            }
        };
        let mut body = Vec::new();
        let mut choices = Vec::new();
        for (i, method) in methods.iter().enumerate() {
            let mut note = method
                .description
                .as_deref()
                .map(|about| markup(&clean(about)))
                .unwrap_or_default();
            if method.in_terminal() {
                if !note.is_empty() {
                    note.push_str(" · ");
                }
                note.push_str("in this terminal; Cornacai comes back after");
                if let Some(argv) = &command {
                    let runs =
                        crate::clean::shell_line(&[argv.clone(), method.args.clone()].concat());
                    body.push(
                        label(format!(
                            "[muted]{} runs[/] [b]$[/] {}",
                            markup(&clean(&method.name)),
                            markup(&runs)
                        ))
                        .auto(),
                    );
                }
            }
            choices.push(Choice::grant(
                &(i + 1).to_string(),
                markup(&clean(&method.name)),
                note,
            ));
        }
        choices.truncate(SIGN_IN_METHODS_SHOWN);
        choices.push(Choice::safe("n", "Not now", "the session stays closed"));
        prompt::prompt(
            Prompt {
                title: "The agent asks you to sign in".to_string(),
                head: None,
                foot: Vec::new(),
                body,
                fills: false,
                choices,
                more_keys: String::new(),
            },
            pick,
        )
    });
}

/// The most sign-in methods the prompt offers: one per digit key.
const SIGN_IN_METHODS_SHOWN: usize = 9;

/// The method a sign-in prompt's answer names: `None` for Esc, for "Not
/// now" (the choice after the `offered` methods), and for anything past
/// them.
fn sign_in_choice(
    methods: &[AuthMethod],
    offered: usize,
    choice: Option<usize>,
) -> Option<AuthMethod> {
    choice
        .filter(|&i| i < offered)
        .and_then(|i| methods.get(i).cloned())
}

/// A tab's title: its number, its name cut to [`TAB_CELLS`], and a mark
/// while it works. The mark has its place whether it shows or not, so
/// the strip keeps its width when a turn starts and ends.
fn tab_title(i: usize, title: &str, busy: bool) -> String {
    let mark = if busy { "…" } else { " " };
    format!("{} {} {mark}", i + 1, markup(&cut_cells(title, TAB_CELLS)))
}

/// The most cells of a session's title a tab shows.
const TAB_CELLS: usize = 24;

/// `text` cut to `cells` characters, ending in `…` when cut.
fn cut_cells(text: &str, cells: usize) -> String {
    if text.chars().count() <= cells {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(cells.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// The session shown, subscribing to which it is.
fn shown(ui: Ui) -> Session {
    let at = ui.active.get();
    ui.sessions
        .with(|sessions| sessions[at.min(sessions.len() - 1)])
}

/// The workspace as the status bar names it: under the home directory as
/// `~/…`, and only its last two directories when it is deep.
pub(crate) fn workspace_name(cwd: &Path) -> String {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let (prefix, rest) = match home.as_deref().and_then(|h| cwd.strip_prefix(h).ok()) {
        Some(rest) => ("~", rest.to_path_buf()),
        None => ("", cwd.to_path_buf()),
    };
    let parts: Vec<String> = rest
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let shown = match parts.len() {
        0 => String::new(),
        1 | 2 => parts.join("/"),
        n => format!("…/{}", parts[n - 2..].join("/")),
    };
    match (prefix, shown.is_empty()) {
        ("~", true) => "~".to_string(),
        ("~", false) => format!("~/{shown}"),
        (_, true) => "/".to_string(),
        (_, false) if parts.len() > 2 => shown,
        (_, false) => format!("/{shown}"),
    }
}

/// A token count in a few characters: `812`, `48k`, `1.2M`.
fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

/// A cost as the status bar says it: `$0.42`, or the amount and its unit.
fn cost_words(cost: &rich_acp::Cost) -> String {
    match cost.currency.to_ascii_uppercase().as_str() {
        "USD" => format!("${:.2}", cost.amount),
        "EUR" => format!("€{:.2}", cost.amount),
        "GBP" => format!("£{:.2}", cost.amount),
        _ => format!("{:.2} {}", cost.amount, clean(&cost.currency)),
    }
}

/// The share of the context in use, from 0 to 1.
fn context_share(usage: &rich_acp::UsageUpdate) -> f64 {
    if usage.size == 0 {
        return 0.0;
    }
    (usage.used as f64 / usage.size as f64).clamp(0.0, 1.0)
}

/// The status bar: the workspace and the mode on the left; the agent,
/// the context in use and the cost so far on the right, from the agent's
/// own `usage_update`.
fn status_row(ui: Ui, cwd: &Path) -> Node {
    let workspace = markup(&cut_cells(&workspace_name(cwd), 40));
    let mode = seg(move || {
        let s = shown(ui);
        match s.mode_name() {
            Some(mode) => format!(" [muted]mode[/] {} ", markup(&mode)),
            None => String::new(),
        }
    })
    // A mode other than the first and plan mode may stop the agent
    // asking: it shows in the warning style.
    .style_with(move || {
        let s = shown(ui);
        match s.mode.get() {
            Some(id) if !s.usual_mode(&id) => "warning".to_string(),
            _ => String::new(),
        }
    });
    let agent = seg(move || match ui.link.get() {
        Link::Lost(_) => {
            " [b][error]the agent disconnected[/][/] [muted](Ctrl+R restarts it)[/] ".to_string()
        }
        _ => format!(" {} ", markup(&ui.agent.get())),
    });
    let context = seg_gauge(
        move || {
            shown(ui)
                .usage
                .with(|u| u.as_ref().map_or(0.0, context_share))
        },
        move || {
            shown(ui).usage.with(|u| match u {
                Some(u) => format!("{:.0}% context", context_share(u) * 100.0),
                None => String::new(),
            })
        },
    )
    .width(14)
    .when(move || {
        shown(ui)
            .usage
            .with(|u| u.as_ref().is_some_and(|u| u.size > 0))
    });
    let used = seg(move || {
        shown(ui).usage.with(|u| match u {
            Some(u) if u.size > 0 => {
                format!(" [muted]{} of {}[/] ", tokens(u.used), tokens(u.size))
            }
            _ => String::new(),
        })
    });
    let cost = seg(move || {
        shown(ui)
            .usage
            .with(|u| match u.as_ref().and_then(|u| u.cost.as_ref()) {
                Some(cost) => format!(" {} ", markup(&cost_words(cost))),
                None => String::new(),
            })
    });
    status_bar(
        [seg(move || format!(" {workspace} ")), mode],
        [agent, context, used, cost],
    )
    // A bar: a surface, a step off the page.
    .style("elevation.surface")
    .name("status")
}

/// A hint's place in the queue for the row's room: sending, cancelling,
/// help and quitting always show; the rest by how often they are wanted;
/// what is rarely wanted is in the help (F1) alone.
fn hint_priority(what: &str) -> u8 {
    match what {
        "send" | "cancel" => 0,
        "help" => 1,
        "quit" => 2,
        "new line" => 3,
        "mode" => 4,
        "shell" | "zoom the shell" => 5,
        "new session" => 6,
        "tab" => 7,
        "close tab" => 8,
        "reopen" => 9,
        _ => u8::MAX,
    }
}

/// The help: every key that works now, from the bindings (and so from a
/// user's `keys.toml`).
fn help(cx: &mut Ctx) {
    cx.help_with(rich_intuituive::HelpOptions::new().title("Cornacai · keys"));
}

/// The first Ctrl+C: it cancels the turn that is running; with none, it
/// asks before quitting. Never quits by itself.
fn interrupt(hub: &Arc<Hub>, ui: Ui, cx: &mut Ctx) {
    let s = ui.current();
    if s.turn.get_untracked() != Turn::Idle {
        return cancel(hub, ui, s, cx);
    }
    let working = ui
        .all()
        .iter()
        .filter(|s| s.turn.get_untracked() != Turn::Idle)
        .count();
    let hub = hub.clone();
    cx.modal_with(prompt::width(80), Size::Auto, prompt::modal(), move || {
        let what = match working {
            0 => "Ctrl+O reopens a session the next time, when the agent kept it.".to_string(),
            1 => "[b][warning]A turn is running in another tab:[/][/] quitting stops the agent."
                .to_string(),
            n => format!(
                "[b][warning]{n} turns are running in other tabs:[/][/] quitting stops the agent."
            ),
        };
        prompt::prompt(
            Prompt {
                title: "Quit Cornacai?".to_string(),
                head: None,
                foot: Vec::new(),
                body: vec![label(what).auto()],
                fills: false,
                choices: vec![
                    Choice::grant("y", "Quit", "Ctrl+C again does too"),
                    Choice::safe("n", "Stay", ""),
                ],
                more_keys: String::new(),
            },
            {
                let hub = hub.clone();
                move |cx, choice| {
                    cx.pop();
                    if choice == Some(0) {
                        for s in ui.all() {
                            keep_conversation(&hub, s);
                        }
                        cx.quit();
                    }
                }
            },
        )
        .on_key("ctrl+c", {
            let hub = hub.clone();
            move |cx| {
                for s in ui.all() {
                    keep_conversation(&hub, s);
                }
                cx.quit()
            }
        })
    });
}

/// Alt+W: closes the tab shown. Its conversation is kept, and its session
/// can be reopened (Ctrl+O); a turn running in it is cancelled first, so
/// that is asked about. The last tab stays.
fn close_tab(
    hub: &Arc<Hub>,
    ui: Ui,
    cx: &mut Ctx,
    focus_prompt: impl Fn(&mut Ctx) + Clone + 'static,
) {
    if ui.sessions.with_untracked(Vec::len) < 2 {
        ui.current()
            .notice("[muted]The last tab stays open: Ctrl+Q quits.[/]");
        return;
    }
    let s = ui.current();
    let close = {
        let hub = hub.clone();
        move |cx: &mut Ctx| {
            // What waits in the tab's queue goes with it: the turn's end
            // would otherwise send the next one from a tab that is gone,
            // with nowhere to show its answer.
            s.queue.update(Vec::clear);
            s.closed.set(true);
            if let Some(id) = s.id.get_untracked() {
                if s.turn.get_untracked() != Turn::Idle {
                    let _ = hub.cancel_turn(&id, s.turn_id.get_untracked());
                }
                invalidate_dialogs(|d| d.session == id, "its tab was closed");
            }
            keep_conversation(&hub, s);
            let at = ui.active.get_untracked();
            ui.sessions
                .update(|all| all.retain(|other| other.key != s.key));
            let left = ui.sessions.with_untracked(Vec::len);
            ui.active.set(at.min(left - 1));
            let _ = cx.after(Duration::ZERO, focus_prompt.clone());
        }
    };
    if s.turn.get_untracked() == Turn::Idle {
        return close(cx);
    }
    cx.modal_with(prompt::width(80), Size::Auto, prompt::modal(), move || {
        let close = close.clone();
        prompt::prompt(
            Prompt {
                title: "Close this tab?".to_string(),
                head: None,
                foot: Vec::new(),
                body: vec![
                    label(
                        "[b][warning]A turn is running in it:[/][/] closing the tab asks the agent \
                         to cancel it.",
                    )
                    .auto(),
                ],
                fills: false,
                choices: vec![
                    Choice::grant("y", "Close it", "the turn is cancelled"),
                    Choice::safe("n", "Keep it open", ""),
                ],
                more_keys: String::new(),
            },
            move |cx, choice| {
                cx.pop();
                if choice == Some(0) {
                    close(cx);
                }
            },
        )
    });
}

/// The shell pane's share of the width, in percent: its bounds and step.
const SHELL_SHARE: (u16, u16, u16) = (20, 80, 10);

/// The whole screen.
fn view(ui: Ui, hub: Arc<Hub>, shell: Option<ShellPane>) -> Node {
    VIEWPORT.with(|v| v.set(Some(rich_intuituive::viewport())));
    let prompts: Rc<RefCell<HashMap<u64, u64>>> = Rc::default();
    let shell_id = Rc::new(RefCell::new(None::<u64>));
    let focus_prompt = {
        let prompts = prompts.clone();
        move |cx: &mut Ctx| {
            let key = ui.current().key;
            if let Some(id) = prompts.borrow().get(&key) {
                cx.focus(*id);
            }
        }
    };
    // intuiTUIve's tab strip: each title padded, no divider, the selected
    // one as the theme draws it (a tinted ground and a bar in the design
    // language, never reverse video); titles are cut to share the width when there are many
    // (each ends in `…` then); clicks select, and the keys stay the
    // screen's (the prompt keeps the focus).
    let strip = tabs(
        move || {
            ui.sessions.with(|sessions| {
                sessions
                    .iter()
                    .enumerate()
                    .map(|(i, session)| tab_title(i, &session.title.get(), session.busy.get()))
                    .collect()
            })
        },
        ui.active,
    )
    .divider("")
    .fit()
    .no_focus()
    .on_select({
        let focus_prompt = focus_prompt.clone();
        move |i, cx| {
            ui.active.set(i);
            let _ = cx.after(Duration::ZERO, focus_prompt.clone());
        }
    })
    .flex(1);
    let tabs = row([strip]).fixed(1);
    let views = {
        let (hub, prompts) = (hub.clone(), prompts.clone());
        switch(
            move || {
                let at = ui.active.get();
                ui.sessions.with(|s| s[at.min(s.len() - 1)].key)
            },
            move |key| {
                let session = ui
                    .sessions
                    .with_untracked(|s| s.iter().find(|s| s.key == key).copied())
                    .expect("a session for its key");
                session_view(hub.clone(), ui, session, prompts.clone())
            },
        )
        .flex(1)
    };
    // The keys that work now, from the bindings' descriptions: they follow
    // a user's keymap (`keys.toml`). When they do not all fit, sending,
    // help and quitting keep their place.
    let hints = key_hints_with(
        KeyHintsOptions::new()
            .keys_as(say_keys)
            .priority(hint_priority),
    );
    let status = status_row(ui, &hub.cwd).fixed(1);
    // The shell pane takes the whole screen while it is zoomed.
    let zoomed = ui.shell_zoom;
    let main = column([tabs, views, status, hints])
        .flex(1)
        .shown_when(move || !(ui.shell_open.get() && zoomed.get()));
    let has_shell = shell.is_some();
    let screen = match shell {
        Some(build) => {
            let pane = build()
                .release_keys("ctrl+t ctrl+q alt+n alt+p alt+z alt+- alt+= f1")
                .node()
                .panel("Shell");
            *shell_id.borrow_mut() = Some(pane.id());
            let share = ui.shell_share;
            let pane = pane
                .size_with(move || {
                    if zoomed.get() {
                        Size::Flex(1)
                    } else {
                        Size::Percent(share.get())
                    }
                })
                .shown_when(move || ui.shell_open.get());
            row([main, pane])
        }
        None => row([main]),
    };
    // Too small to hold a prompt and a line of the conversation: say so,
    // rather than draw fragments. The keys still work (Ctrl+Q quits).
    let small = || {
        let (columns, rows) = screen_size();
        (columns, rows) != (0, 0) && (columns < MIN_SIZE.0 || rows < MIN_SIZE.1)
    };
    let notice = label(format!(
        "[b]Cornacai[/] needs {} columns and {} rows.\nMake the terminal larger; Ctrl+Q quits.",
        MIN_SIZE.0, MIN_SIZE.1
    ))
    .flex(1)
    .shown_when(small);
    let mut screen = column([notice, screen.flex(1).shown_when(move || !small())]);
    for n in 1..=9usize {
        let focus_prompt = focus_prompt.clone();
        screen = screen.on_key(&format!("alt+{n}"), move |cx| {
            if n <= ui.sessions.with_untracked(Vec::len) {
                ui.active.set(n - 1);
                let _ = cx.after(Duration::ZERO, focus_prompt.clone());
            }
        });
    }
    let resize = move |by: i32| {
        move |_: &mut Ctx| {
            let (least, most, step) = SHELL_SHARE;
            ui.shell_share.update(|share| {
                let next = i32::from(*share) + by * i32::from(step);
                *share = next.clamp(i32::from(least), i32::from(most)) as u16;
            });
        }
    };
    screen
        .bind_id("help.show", "f1", "help", help)
        .bind_id("app.quit", "ctrl+q", "quit", {
            let hub = hub.clone();
            move |cx| {
                for s in ui.all() {
                    keep_conversation(&hub, s);
                }
                cx.quit()
            }
        })
        .bind_id(
            "app.interrupt",
            "ctrl+c",
            "cancel the turn, or ask to quit",
            {
                let hub = hub.clone();
                move |cx| interrupt(&hub, ui, cx)
            },
        )
        .bind_id("shell.toggle", "ctrl+t", "shell", {
            let focus_prompt = focus_prompt.clone();
            let shell_id = shell_id.clone();
            move |cx| {
                if !has_shell {
                    ui.current()
                        .notice("[warning]No shell pane:[/] no shell is configured.");
                    return;
                }
                let open = !ui.shell_open.get_untracked();
                ui.shell_open.set(open);
                match (*shell_id.borrow(), open) {
                    (Some(id), true) => {
                        let _ = cx.after(Duration::ZERO, move |cx| cx.focus_within(id));
                    }
                    _ => {
                        ui.shell_zoom.set(false);
                        focus_prompt(cx)
                    }
                }
            }
        })
        .bind_when(move || ui.shell_open.get(), "alt+z", "zoom the shell", {
            let shell_id = shell_id.clone();
            move |cx| {
                ui.shell_zoom.update(|z| *z = !*z);
                if let Some(id) = *shell_id.borrow() {
                    let _ = cx.after(Duration::ZERO, move |cx| cx.focus_within(id));
                }
            }
        })
        .binding_id("shell.zoom")
        .bind_when(
            move || ui.shell_open.get() && !ui.shell_zoom.get(),
            "alt+=",
            "widen the shell",
            resize(1),
        )
        .binding_id("shell.widen")
        .bind_when(
            move || ui.shell_open.get() && !ui.shell_zoom.get(),
            "alt+-",
            "narrow the shell",
            resize(-1),
        )
        .binding_id("shell.narrow")
        .bind_id("session.new", "ctrl+n", "new session", {
            let hub = hub.clone();
            let focus_prompt = focus_prompt.clone();
            move |cx| {
                if !ready(ui) {
                    return;
                }
                let key = ui.next_key.get_untracked();
                ui.next_key.set(key + 1);
                let session = Session::new(key);
                ui.sessions.update(|s| s.push(session));
                ui.active.set(ui.sessions.with_untracked(Vec::len) - 1);
                let (hub, proxy) = (hub.clone(), cx.proxy());
                let generation = hub.generation();
                thread::spawn(move || {
                    open_session(&hub, &proxy, ui, generation, session, Open::New)
                });
                let _ = cx.after(Duration::ZERO, focus_prompt.clone());
            }
        })
        .bind_id("tab.next", "alt+n", "tab", {
            let focus_prompt = focus_prompt.clone();
            move |cx| {
                let n = ui.sessions.with_untracked(Vec::len);
                ui.active.update(|a| *a = (*a + 1) % n);
                let _ = cx.after(Duration::ZERO, focus_prompt.clone());
            }
        })
        // One hint for the pair, `Alt+N/P tab`.
        .listed_as("alt+n alt+p")
        .bind_id("tab.previous", "alt+p", "previous tab", {
            let focus_prompt = focus_prompt.clone();
            move |cx| {
                let n = ui.sessions.with_untracked(Vec::len);
                ui.active.update(|a| *a = (*a + n - 1) % n);
                let _ = cx.after(Duration::ZERO, focus_prompt.clone());
            }
        })
        .unlisted()
        .bind_id("tab.close", "alt+w", "close tab", {
            let hub = hub.clone();
            let focus_prompt = focus_prompt.clone();
            move |cx| close_tab(&hub, ui, cx, focus_prompt.clone())
        })
        .bind_id("session.reopen", "ctrl+o", "reopen", {
            let hub = hub.clone();
            let focus_prompt = focus_prompt.clone();
            move |cx| {
                if ready(ui) {
                    reopen_list(cx, ui, &hub, focus_prompt.clone());
                }
            }
        })
        .bind_id("log.show", "f2", "agent log", move |cx| {
            cx.modal(Size::Percent(90), Size::Percent(80), move || {
                scroll(text(move || {
                    let logs = ui.logs.get();
                    if logs.is_empty() {
                        "[muted]The agent has written nothing to its log.[/]".to_string()
                    } else {
                        markup(&logs.join("\n"))
                    }
                }))
                .follow_end()
                .panel("Agent log")
                .on_key("escape f2 q", |cx| cx.pop())
            })
        })
        .bind_id("activity.show", "f3", "tool activity", move |cx| {
            activity(cx, ui.current())
        })
        .bind_id("tool.inspect", "f4", "inspect a tool call", move |cx| {
            let s = ui.current();
            match s.selected.get_untracked().or_else(|| last_tool(s)) {
                Some(i) => inspect(cx, s, i),
                None => s.notice("[muted]No tool call to inspect yet.[/]"),
            }
        })
        .bind_id("agent.restart", "ctrl+r", "restart the agent", move |cx| {
            restart(cx, &hub, ui)
        })
}

/// Whether the agent is connected; when not, the current tab says why
/// and what to do.
fn ready(ui: Ui) -> bool {
    match ui.link.get_untracked() {
        Link::Ready => true,
        Link::Lost(_) => {
            ui.current()
                .notice("[warning]The agent is not connected:[/] Ctrl+R restarts it.");
            false
        }
        Link::Starting | Link::Restarting => {
            ui.current().notice("[muted]The agent is starting.[/]");
            false
        }
    }
}

/// Keys as the hints row says them: `Ctrl+N`, `Enter`, `F2`, and a pair
/// with the same modifiers as `Alt+N/P`. A letter alone stays as it is
/// (`n` is not `N`).
fn say_keys(keys: &str) -> String {
    let word = |part: &str| -> String {
        let mut chars = part.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    };
    let mut out = String::new();
    let mut first_held = None;
    for (i, key) in keys.split('/').enumerate() {
        let (held, base) = match key.strip_suffix("++") {
            Some(held) => (held, "+"),
            None => key.rsplit_once('+').unwrap_or(("", key)),
        };
        let held: Vec<String> = held
            .split('+')
            .filter(|p| !p.is_empty())
            .map(word)
            .collect();
        let held = held.join("+");
        if i > 0 {
            out.push('/');
        }
        // A key after the first, held with the same modifiers: `/P`.
        let same = i > 0 && first_held.as_deref() == Some(held.as_str());
        if held.is_empty() && base.chars().count() == 1 {
            out.push_str(base);
        } else if held.is_empty() || same {
            out.push_str(&word(base));
        } else {
            out.push_str(&format!("{held}+{}", word(base)));
        }
        if i == 0 {
            first_held = Some(held);
        }
    }
    out
}

/// The rows a page of the conversation scrolls: what it shows, less a few
/// kept for context.
fn page_rows() -> u64 {
    let (_, rows) = screen_size_untracked();
    u64::from(rows.saturating_sub(10).max(3))
}

/// Scrolls `s`'s conversation `rows` up (negative) or down, from the
/// keyboard, whatever has the focus. Going up leaves the end; `End` or
/// Alt+L follows it again.
fn scroll_by(s: Session, rows: i64) {
    if rows < 0 {
        s.follow.set(false);
        s.offset
            .update(|offset| *offset = offset.saturating_sub(rows.unsigned_abs()));
    } else if !s.follow.get_untracked() {
        s.offset
            .update(|offset| *offset = offset.saturating_add(rows as u64));
    }
}

/// The most rows of a plan shown step by step.
const PLAN_ROWS: usize = 8;

/// Whether `s`'s plan is shown step by step: as the user set it (F6),
/// else while a turn runs on it in a terminal tall enough to spare the
/// rows. A finished plan folds to its line.
fn plan_open(s: Session) -> bool {
    if let Some(pinned) = s.plan_pin.get() {
        return pinned;
    }
    let (_, rows) = screen_size();
    let done = s.plan_line().is_none_or(|(done, total, _)| done == total);
    s.turn.get() != Turn::Idle && !done && rows >= 30
}

/// The plan: one line (how far it is, and the step in hand), or its steps
/// as intuiTUIve's checklist while it is open.
fn plan_view(s: Session) -> Node {
    let line = text(move || {
        let Some((done, total, step)) = s.plan_line() else {
            return String::new();
        };
        let fold = if plan_open(s) { "folds" } else { "opens" };
        if done == total {
            format!("[b]Plan[/] [success]✓[/] {done}/{total} done [muted]· F6 {fold} it[/]")
        } else {
            format!(
                "[b]Plan[/] {done}/{total} [muted]·[/] {} [muted]· F6 {fold} it[/]",
                markup(&step)
            )
        }
    })
    .fixed(1);
    let list = steps(
        move || {
            s.plan
                .with(|p| p.iter().map(|e| markup(&e.content)).collect())
        },
        move |i| {
            s.plan.with(|p| {
                p.get(i)
                    .map_or(StepState::Pending, |e| step_state(&e.status))
            })
        },
    )
    .padding(0, 1)
    .size_with(move || Size::Fixed(s.plan.with(Vec::len).min(PLAN_ROWS) as u16))
    .shown_when(move || plan_open(s));
    column([line, list])
        .auto()
        .shown_when(move || s.plan.with(|p| !p.is_empty()))
}

/// The slash commands of `commands` that match `query` (what is typed
/// after the `/`), best first: a name starting with it, then one holding
/// it, then one holding its letters in order.
fn slash_candidates(
    commands: &[rich_acp::AvailableCommand],
    query: &str,
) -> Vec<rich_intuituive::complete::Completion> {
    let wanted = query.to_lowercase();
    let mut hits: Vec<(u8, &rich_acp::AvailableCommand)> = commands
        .iter()
        .filter_map(|command| {
            let name = command.name.to_lowercase();
            let rank = if name.starts_with(&wanted) {
                0
            } else if name.contains(&wanted) {
                1
            } else {
                let mut letters = name.chars();
                wanted
                    .chars()
                    .all(|c| letters.any(|n| n == c))
                    .then_some(2)?
            };
            Some((rank, command))
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.name.cmp(&b.1.name)));
    hits.into_iter()
        .take(12)
        .map(|(_, command)| {
            let about = clean(&command.description).replace('\n', " ");
            rich_intuituive::complete::Completion::new(0..query.len(), clean(&command.name))
                .detail(cut_cells(&about, 60))
        })
        .collect()
}

/// One session's conversation, plan and prompt.
fn session_view(
    hub: Arc<Hub>,
    ui: Ui,
    session: Session,
    prompts: Rc<RefCell<HashMap<u64, u64>>>,
) -> Node {
    let s = session;
    let cwd = hub.cwd.clone();
    // Built only near the view, so a long conversation costs a screenful;
    // the entry at the top keeps its row as those above it grow, and the
    // position and whether it follows the end are the session's, kept
    // across tab switches.
    let transcript = scroll_virtual_with(
        move || s.entries.with(Vec::len),
        // A tool call and a notice are a line; an answer is a guess.
        move |i| {
            s.entries.with_untracked(|entries| match entries.get(i) {
                Some(Entry::Tool { .. } | Entry::Notice(_) | Entry::Reads(_) | Entry::Kept(_)) => 1,
                _ => 3,
            })
        },
        move |i| entry_view(s, i),
        s.offset,
    )
    .follow_end_with(s.follow)
    .reveal_item(s.reveal)
    .flex(1)
    .shown_when(move || s.entries.with(|e| !e.is_empty()));
    // Nothing said yet: what Cornacai is connected to, and what to do.
    let welcome = crate::welcome::welcome(ui, s, &cwd)
        .flex(1)
        .shown_when(move || s.entries.with(Vec::is_empty));
    // Away from the end: what has arrived below, and the way back.
    let below = text(move || match s.unseen() {
        0 => "[muted]↑ reading back · End returns to the latest[/]".to_string(),
        1 => {
            "[b][warning]↓ 1 new entry below[/][/] [muted]· End jumps to the latest[/]".to_string()
        }
        n => {
            format!("[b][warning]↓ {n} new entries below[/][/] [muted]· End jumps to the latest[/]")
        }
    })
    .fixed(1)
    .shown_when(move || !s.follow.get());
    let plan = plan_view(s);
    let walk = rich_intuituive::files::listing::walk(&cwd)
        .skip_dir(".git")
        .skip_dir("target")
        .skip_dir("node_modules");
    let send_hub = hub.clone();
    let prompt = text_area(s.prompt)
        // A queued prompt taken back to edit goes on from its end.
        .caret(rich_intuituive::Caret::End)
        .grow(1, 8)
        .submit_on("enter")
        .newline_on("shift+enter alt+enter ctrl+j")
        .placeholder("Ask the agent…   @ a file   / a command   ? the keys")
        .complete_at('@', path_completer(walk))
        // The agent's own commands, as it advertised them.
        .complete_at('/', move |query| {
            s.commands
                .with_untracked(|commands| slash_candidates(commands, query))
        })
        // The list stays clear of the box's border.
        .completion_clearance(1)
        .history(hub.history())
        // A shell's editing keys: Ctrl+A/E, Ctrl+K/U/W, Alt+B/F, Ctrl+Y.
        .emacs_keys()
        // These are the screen's: tabs and sessions (Ctrl+N), the turn
        // (Ctrl+C), and the conversation's scrolling.
        .rebind_key("up", "up")
        .rebind_key("down", "down")
        .rebind_key("copy", "")
        .rebind_key("delete", "delete")
        .rebind_key("page-up", "")
        .rebind_key("page-down", "")
        .rebind_key("top", "")
        .rebind_key("bottom", "")
        // Shift+Tab is the mode's key, as in other agents' prompts.
        .rebind_key("outdent", "")
        // With nothing typed there is no line to move in: these scroll
        // the conversation.
        .pass_when_empty("home end ctrl+u ctrl+d")
        .on_submit(move |text, cx| send(&send_hub, ui, s, text, cx))
        // The text area's own keys, listed for the hints row and the help:
        // it takes them before these bindings would run.
        .bind("enter", "send", |_| {})
        .bind("alt+enter shift+enter ctrl+j", "new line", |_| {})
        .listed_as("alt+enter")
        .autofocus();
    prompts.borrow_mut().insert(s.key, prompt.id());
    // `?` alone in an empty prompt opens the help, as F1 does.
    watch(
        move || s.prompt.with(|p| p == "?"),
        move |asked, _| {
            if asked {
                s.prompt.set(String::new());
                let _ = rich_intuituive::after(Duration::ZERO, help);
            }
        },
    );
    let prompt = prompt.panel_with(move || prompt_status(ui.link.get(), s));
    // The follow-ups waiting, and whether they wait for the user.
    let queued = text(move || {
        let items = s.queue.with(|q| {
            q.iter()
                .map(|item| markup(&first_line(&item.text)))
                .collect::<Vec<_>>()
        });
        let head = match s.paused.get() {
            Some(why) => format!(
                "[b][warning]Queued, paused[/][/] [muted]({}; Alt+Q or r in F5 resumes)[/]",
                markup(&why)
            ),
            None => "[b]Queued[/] [muted](sent one at a time; F5 edits)[/]".to_string(),
        };
        let list: Vec<String> = items
            .iter()
            .enumerate()
            .take(3)
            .map(|(i, line)| format!("  {}. {line}", i + 1))
            .collect();
        let more = match items.len() {
            n if n > 3 => format!("\n  [muted]and {} more[/]", n - 3),
            _ => String::new(),
        };
        format!("{head}\n{}{more}", list.join("\n"))
    })
    .auto()
    .shown_when(move || s.queue.with(|q| !q.is_empty()));
    let mode_hub = hub.clone();
    let queue_hub = hub.clone();
    let list_hub = hub.clone();
    column([welcome, transcript, below, plan, queued, prompt.auto()])
        .bind_when(
            move || s.turn.get_untracked() != Turn::Idle,
            "escape",
            "cancel",
            {
                let hub = hub.clone();
                move |cx| cancel(&hub, ui, s, cx)
            },
        )
        .binding_id("turn.cancel")
        // One hint, `Shift+Tab mode`, when the agent has modes to change
        // between; Alt+M, which lists them, is in the help.
        .bind_when(
            move || s.modes.with(|m| m.len() > 1),
            "shift+tab",
            "mode",
            move |cx| next_mode(&mode_hub, s, cx),
        )
        .binding_id("mode.next")
        .bind_when(
            move || s.modes.with(|m| m.len() > 1),
            "alt+m",
            "choose a mode from the list",
            {
                let hub = hub.clone();
                move |cx| choose_mode(&hub, s, cx)
            },
        )
        .binding_id("mode.choose")
        // The conversation scrolls from the keyboard while the prompt has
        // the focus.
        .bind("pageup", "scroll the conversation", move |_| {
            scroll_by(s, -(page_rows() as i64))
        })
        .binding_id("transcript.page_up")
        .listed_as("pageup pagedown")
        .bind_hidden("pagedown", "page down", move |_| {
            scroll_by(s, page_rows() as i64)
        })
        .binding_id("transcript.page_down")
        .bind(
            "ctrl+u",
            "scroll half a page (with the prompt empty)",
            move |_| scroll_by(s, -((page_rows() / 2).max(1) as i64)),
        )
        .binding_id("transcript.half_up")
        .listed_as("ctrl+u ctrl+d")
        .bind_hidden("ctrl+d", "half a page down", move |_| {
            scroll_by(s, (page_rows() / 2).max(1) as i64)
        })
        .binding_id("transcript.half_down")
        .bind(
            "ctrl+home home",
            "the start of the conversation",
            move |_| {
                s.follow.set(false);
                s.offset.set(0);
            },
        )
        .binding_id("transcript.start")
        .bind(
            "ctrl+end end alt+l",
            "the latest of the conversation",
            move |_| s.follow.set(true),
        )
        .binding_id("transcript.latest")
        .bind("f6", "open or fold the plan", move |_| {
            let open = plan_open(s);
            s.plan_pin.set(Some(!open));
        })
        .binding_id("plan.toggle")
        .bind(
            "alt+q",
            "queue the prompt, or resume the queue",
            move |cx| enqueue(&queue_hub, ui, s, cx),
        )
        .binding_id("prompt.queue")
        .bind("f5", "the queued prompts", move |cx| {
            queue_list(cx, &list_hub, ui, s)
        })
        .binding_id("queue.show")
}

/// The prompt box's title: whether a prompt can be sent, and if not, why
/// and what to do.
fn prompt_status(link: Link, s: Session) -> String {
    match link {
        Link::Lost(_) => {
            return "[b][error]the agent disconnected[/][/] [muted](Ctrl+R restarts it; your draft \
                    stays)[/]"
                .to_string();
        }
        Link::Restarting => return "[muted]restarting the agent…[/]".to_string(),
        Link::Starting | Link::Ready => {}
    }
    match (s.id.get(), s.turn.get(), s.busy.get()) {
        (None, ..) => "[muted]waiting for the agent…[/]".to_string(),
        (Some(_), Turn::Running, _) => {
            "[warning]the agent is working[/] [muted](Esc cancels · Enter queues)[/]".to_string()
        }
        (Some(_), Turn::Cancelling, _) => {
            "[warning]cancelling…[/] [muted](until the agent ends the turn)[/]".to_string()
        }
        (Some(_), Turn::Stalled, _) => {
            "[b][error]the agent has not stopped[/][/] [muted](Esc asks \
                                        again · Ctrl+R restarts it)[/]"
                .to_string()
        }
        (Some(_), Turn::Idle, true) => "[muted]opening…[/]".to_string(),
        (Some(_), Turn::Idle, false) => "Prompt".to_string(),
    }
}

/// How long the app waits to hear that a cancel was written.
const CANCEL_WAIT: Duration = Duration::from_millis(250);

impl Hub {
    /// `session/cancel` for turn `turn` of session `id`: sent now, or,
    /// while the turn's prompt is still on its way to the agent, right
    /// after it (see [`Hub::unsent`]).
    fn cancel_turn(&self, id: &SessionId, turn: u64) -> Result<(), rich_acp::Error> {
        let mut unsent = self
            .unsent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(wanted) = unsent.get_mut(&turn) {
            *wanted = true;
            return Ok(());
        }
        // (The lock is held: a prompt cannot slip in between.)
        let Some((_, connection)) = self.current() else {
            return Err(rich_acp::Error::Closed);
        };
        // On a thread of its own: writing to an agent that has stopped
        // reading waits for it, and the app does not. Not written by then,
        // it goes when the agent reads again; the turn is shown as asked to
        // stop, and as stalled after the grace.
        let (tx, rx) = std::sync::mpsc::channel();
        let id = id.clone();
        thread::spawn(move || {
            let _ = tx.send(connection.cancel(&id));
        });
        rx.recv_timeout(CANCEL_WAIT).unwrap_or(Ok(()))
    }
}

/// Esc during a turn: ask the agent to cancel it. The turn goes on until
/// the agent ends it; after the grace period, the tab says the agent has
/// not stopped and how to restart it. A cancel that could not be sent
/// says so, and leaves the turn running.
fn cancel(hub: &Arc<Hub>, ui: Ui, s: Session, cx: &mut Ctx) {
    let Some(id) = s.id.get_untracked() else {
        return;
    };
    let sent = hub.cancel_turn(&id, s.turn_id.get_untracked());
    if let Err(e) = sent {
        s.notice(format!(
            "[error]The cancel was not sent:[/] {}. The turn goes on: Esc tries again, Ctrl+R \
             restarts the agent.",
            markup(&e.to_string())
        ));
        return;
    }
    let again = s.turn.get_untracked() != Turn::Running;
    s.turn.set(Turn::Cancelling);
    invalidate_dialogs(|d| d.session == id, "the turn was cancelled");
    s.notice(if again {
        "[muted]Asked the agent again to cancel…[/]"
    } else {
        "[muted]Cancelling…[/]"
    });
    let (turn, grace) = (s.turn_id.get_untracked(), hub.cancel_grace);
    let _ = cx.after(grace, move |_| {
        if s.turn_id.get_untracked() != turn || s.turn.get_untracked() != Turn::Cancelling {
            return;
        }
        s.turn.set(Turn::Stalled);
        let tabs = match ui.sessions.with_untracked(Vec::len) {
            1 => "this tab uses".to_string(),
            n => format!("all {n} tabs use"),
        };
        s.notice(format!(
            "[warning]The agent has not stopped[/] {} s after the cancel. The turn stays open \
             until it ends it: wait, Esc asks again, or Ctrl+R restarts the agent ({tabs} \
             it; nothing is sent again).",
            grace.as_secs_f32()
        ));
    });
}

/// Send `text` as a prompt turn of `s`. Not while the agent is away or
/// a turn of `s` is open (even one asked to cancel): the draft stays.
fn send(hub: &Arc<Hub>, ui: Ui, s: Session, text: &str, cx: &mut Ctx) {
    let text = text.trim_end().to_string();
    if text.trim().is_empty() {
        return;
    }
    match ui.link.get_untracked() {
        Link::Ready => {}
        Link::Lost(_) => {
            s.notice(
                "[warning]The agent is not connected:[/] Ctrl+R restarts it. Your prompt is kept.",
            );
            return;
        }
        Link::Starting | Link::Restarting => {
            s.notice(
                "[warning]The agent is starting:[/] your prompt is kept; send it once it is ready.",
            );
            return;
        }
    }
    if s.busy.get_untracked() {
        // The agent is working: the prompt waits its turn, in view above
        // the prompt box.
        let links = prompt_request(SessionId::from(""), &text, &hub.cwd).prompt[1..].to_vec();
        s.queue.update(|q| q.push(Queued { text, links }));
        s.prompt.set(String::new());
        return;
    }
    let Some(id) = s.id.get_untracked() else {
        s.notice("[warning]The session has not opened yet.[/]");
        return;
    };
    let request = prompt_request(id, &text, &hub.cwd);
    s.prompt.set(String::new());
    start_turn(hub, &cx.proxy(), s, text, request, false);
}

/// Starts a prompt turn of `s` with `request`, whose text is `text`;
/// `host` when the host program sent it, not the person.
fn start_turn(
    hub: &Arc<Hub>,
    proxy: &Proxy,
    s: Session,
    text: String,
    request: PromptRequest,
    host: bool,
) {
    let mentions = request
        .prompt
        .iter()
        .filter_map(|block| match block {
            rich_acp::ContentBlock::ResourceLink(link) => link.title.clone(),
            _ => None,
        })
        .collect();
    s.push(Entry::User {
        text: text.clone(),
        mentions,
        host,
    });
    let turn = hub.turns.fetch_add(1, Ordering::SeqCst) + 1;
    s.turn_id.set(turn);
    s.turn.set(Turn::Running);
    s.busy.set(true);
    s.asks.update(|a| a.reviewed.clear());
    let (hub, proxy) = (hub.clone(), proxy.clone());
    let generation = hub.generation();
    // Until its prompt is written, a cancel of this turn waits for it.
    hub.unsent
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(turn, false);
    thread::spawn(move || {
        hub.touch(&request.session_id, Some(&text));
        run_prompt(&hub, &proxy, generation, s, turn, request);
    });
}

/// Prompt turn `turn` of `s` under runtime `generation`, on the calling
/// thread; signs in first when the agent asks for it. Its end is shown
/// only while it is still `s`'s turn and the runtime the current one: a
/// turn already ended here (the agent went, or was restarted) stays
/// ended, and a newer one is not touched.
fn run_prompt(
    hub: &Arc<Hub>,
    proxy: &Proxy,
    generation: u64,
    s: Session,
    turn: u64,
    request: PromptRequest,
) {
    let result = match hub.connection_at(generation) {
        Some(connection) => {
            let pending = connection.start_prompt(request.clone());
            // The prompt is written (or failed): a cancel asked before
            // goes now, after it; one asked from here on goes at once.
            let wanted = hub
                .unsent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&turn);
            if wanted == Some(true) && pending.is_ok() {
                let _ = connection.cancel(&request.session_id);
            }
            pending.and_then(rich_acp::Pending::wait)
        }
        None => {
            hub.unsent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&turn);
            Err(rich_acp::Error::Closed)
        }
    };
    if let Err(e) = &result
        && auth_required(e)
    {
        return sign_in(hub, proxy, generation, Retry::Prompt(s, turn, request));
    }
    let (owner, by) = (hub.clone(), proxy.clone());
    on_current(hub, proxy, generation, move || {
        end_turn(&owner, &by, s, turn, result)
    });
}

/// Turn `turn` of `s` has ended as `result` says; the queue goes on after
/// a turn that ended normally, and waits for the user after any other.
fn end_turn(
    hub: &Arc<Hub>,
    proxy: &Proxy,
    s: Session,
    turn: u64,
    result: Result<rich_acp::PromptResponse, rich_acp::Error>,
) {
    if s.turn_id.get_untracked() != turn || s.turn.get_untracked() == Turn::Idle {
        return;
    }
    // The connection closed: the disconnection ends every turn, and says
    // so in every tab.
    if matches!(result, Err(rich_acp::Error::Closed)) {
        return;
    }
    let asked_to_cancel = s.turn.get_untracked() != Turn::Running;
    s.busy.set(false);
    s.turn.set(Turn::Idle);
    // A call still open when its turn ends no longer runs: its spinner
    // stops, and its card says why.
    s.stop_open_calls(match &result {
        Ok(done) if done.stop_reason == StopReason::Cancelled => "the turn was cancelled",
        Ok(_) => "the turn ended",
        Err(_) => "the turn failed",
    });
    keep_conversation(hub, s);
    let ended = match &result {
        Ok(done) => Ended::Stopped(done.stop_reason.as_str().to_string()),
        Err(e) => Ended::Failed(e.to_string()),
    };
    match &result {
        Ok(done) if done.stop_reason == StopReason::EndTurn => {}
        Ok(done) if done.stop_reason == StopReason::Cancelled => {
            s.pause_queue("the turn was cancelled")
        }
        Ok(done) => s.pause_queue(&format!("the turn ended: {}", done.stop_reason.as_str())),
        Err(rich_acp::Error::Io(_)) => {
            s.pause_queue("the last prompt may not have reached the agent")
        }
        Err(_) => s.pause_queue("the last prompt failed"),
    }
    match result {
        Ok(done) if done.stop_reason == StopReason::EndTurn && asked_to_cancel => {
            s.notice("[muted]The turn ended before the cancel took effect.[/]")
        }
        Ok(done) if done.stop_reason == StopReason::EndTurn => {}
        Ok(done) if done.stop_reason == StopReason::Cancelled => {
            s.notice("[muted]The turn was cancelled.[/]")
        }
        Ok(done) => s.notice(format!(
            "[warning]The turn ended early:[/] {}",
            stop_words(&done.stop_reason)
        )),
        Err(e @ rich_acp::Error::Io(_)) => s.notice(format!(
            "[error]The prompt may not have reached the agent:[/] {}. It is not sent again; \
             Ctrl+R restarts the agent.",
            markup(&e.to_string())
        )),
        Err(e) => s.notice(format!(
            "[error]The prompt failed:[/] {}",
            markup(&e.to_string())
        )),
    }
    // The host's first prompt may still wait: the person's turn was running
    // when the starting mode was set.
    if host_turn_end(hub, proxy, s, ended) {
        host_first(hub, proxy, s);
    }
}

/// Opens the host program's part of `s`, just opened or reopened: in the
/// first tab, the starting mode ([`Options::start_mode`]) and then the
/// first prompt ([`Options::first_prompt`]). What was queued goes after.
fn host_begin(hub: &Arc<Hub>, proxy: &Proxy, s: Session) {
    let mode = hub
        .host
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .mode
        .clone();
    let Some(mode) = mode.filter(|_| s.key == HOST_TAB) else {
        return host_first(hub, proxy, s);
    };
    if s.mode.get_untracked().as_deref() == Some(mode.as_str()) {
        host_block(hub, None);
        return host_first(hub, proxy, s);
    }
    let offered = s
        .modes
        .with_untracked(|modes| modes.iter().any(|m| m.id.0 == mode));
    let Some(session_id) = s.id.get_untracked().filter(|_| offered) else {
        host_block(
            hub,
            Some((s, format!("this agent does not offer a mode `{mode}`"))),
        );
        return dispatch_next(hub, proxy, s);
    };
    // Nothing of the host's goes until the agent has agreed.
    host_block(hub, None);
    hub.host.lock().unwrap_or_else(|e| e.into_inner()).blocked = true;
    let (hub, proxy) = (hub.clone(), proxy.clone());
    let generation = hub.generation();
    thread::spawn(move || {
        let Some(connection) = hub.connection_at(generation) else {
            return;
        };
        let id = rich_acp::SessionModeId::from(mode.as_str());
        let result = connection
            .set_session_mode(rich_acp::SetSessionModeRequest::new(session_id, id))
            .map_err(|e| control_error(&e));
        let (owner, by) = (hub.clone(), proxy.clone());
        on_current(&hub, &proxy, generation, move || match result {
            Ok(_) => {
                let name = markup(
                    &s.modes
                        .with_untracked(|m| crate::session::mode_name(m, &mode)),
                );
                s.picked_mode(&mode);
                s.mode.set(Some(mode));
                s.notice(format!(
                    "[muted]The host program started this session in {name} mode.[/]"
                ));
                host_block(&owner, None);
                host_first(&owner, &by, s);
            }
            Err(e) => {
                host_block(&owner, Some((s, e)));
                dispatch_next(&owner, &by, s);
            }
        });
    });
}

/// Whether the host's starting mode could be set: `Some` when it could
/// not, with the tab to say so in and why. While it is not set, nothing
/// of the host's is sent.
fn host_block(hub: &Hub, why: Option<(Session, String)>) {
    let mut host = hub.host.lock().unwrap_or_else(|e| e.into_inner());
    host.blocked = why.is_some();
    let Some((s, why)) = why else {
        return;
    };
    let unsent = if host.first.is_some() {
        " Its prompt was not sent."
    } else {
        ""
    };
    s.notice(format!(
        "[error]The host program's starting mode could not be set:[/] {}.{unsent} Nothing of \
         the host's is sent in another mode; [b]Ctrl+R[/] restarts the agent and tries again.",
        markup(&why)
    ));
}

/// Sends the host's first prompt in `s`, the first tab, if it has not
/// gone yet; else what was queued.
fn host_first(hub: &Arc<Hub>, proxy: &Proxy, s: Session) {
    let ready = s.key == HOST_TAB
        && !s.busy.get_untracked()
        && !s.closed.get_untracked()
        && hub.current().is_some();
    let first = match s.id.get_untracked() {
        Some(id) if ready => {
            let mut host = hub.host.lock().unwrap_or_else(|e| e.into_inner());
            if host.blocked {
                None
            } else {
                host.first.take().map(|text| (id, text))
            }
        }
        _ => None,
    };
    match first {
        Some((id, text)) => host_send(hub, proxy, s, id, text),
        None => dispatch_next(hub, proxy, s),
    }
}

/// Starts a turn of `s` with the host's `text`, as plain text.
fn host_send(hub: &Arc<Hub>, proxy: &Proxy, s: Session, id: SessionId, text: String) {
    let request = PromptRequest::new(id, vec![rich_acp::ContentBlock::text(&text)]);
    start_turn(hub, proxy, s, text, request, true);
}

/// The agent's last message since `s`'s last prompt, and whether that
/// prompt was the host's.
fn last_turn(s: Session) -> (String, bool) {
    s.entries.with_untracked(|entries| {
        let from = entries
            .iter()
            .rposition(|e| matches!(e, Entry::User { .. }));
        let host = from.is_some_and(|at| matches!(entries[at], Entry::User { host: true, .. }));
        let message = entries[from.map_or(0, |at| at + 1)..]
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Agent { doc, .. } => Some(doc.get_untracked()),
                _ => None,
            })
            .unwrap_or_default();
        (message, host)
    })
}

/// Tells the host program that a turn of `s` ended as `ended`
/// ([`Options::on_turn_end`]), and does what it answers. Whether the
/// queue goes on as with no host: not after a prompt of the host's, nor
/// when it closes the app.
fn host_turn_end(hub: &Arc<Hub>, proxy: &Proxy, s: Session, ended: Ended) -> bool {
    let Some(id) = s.id.get_untracked().or_else(|| s.previous.get_untracked()) else {
        return true;
    };
    let gone = matches!(ended, Ended::AgentGone(_));
    let (last_message, from_host) = last_turn(s);
    let turn = TurnEnd {
        session_id: id.as_str().to_string(),
        ended,
        last_message,
        from_host,
    };
    let (next, blocked) = {
        let mut host = hub.host.lock().unwrap_or_else(|e| e.into_inner());
        let blocked = host.blocked;
        match host.on_turn_end.as_mut() {
            Some(then) => (then(&turn), blocked),
            None => return true,
        }
    };
    let text = match next {
        Next::Wait => return true,
        Next::Quit => {
            proxy.run_with(|cx| cx.quit());
            return false;
        }
        Next::Prompt(text) if text.trim().is_empty() => return true,
        Next::Prompt(text) => text,
    };
    let why = if gone || hub.current().is_none() {
        "the agent is not connected"
    } else if blocked {
        "its starting mode is not set"
    } else if s.closed.get_untracked() {
        "its tab was closed"
    } else if s.busy.get_untracked() {
        "the session is busy"
    } else {
        ""
    };
    match s.id.get_untracked() {
        Some(id) if why.is_empty() => {
            host_send(hub, proxy, s, id, text);
            false
        }
        _ => {
            s.notice(format!(
                "[warning]The host program's prompt was not sent:[/] {}.",
                if why.is_empty() {
                    "the session is not open"
                } else {
                    why
                }
            ));
            true
        }
    }
}

/// Why a turn ended other than normally, in words.
fn stop_words(reason: &StopReason) -> String {
    match reason.as_str() {
        "max_tokens" => "the answer reached the agent's length limit.".to_string(),
        "max_turn_requests" => "the agent reached its limit of steps for one turn.".to_string(),
        "refusal" => "the agent declined to go on.".to_string(),
        other => format!("{}.", markup(other)),
    }
}

/// Sends `s`'s next queued prompt, if the session is open and idle under
/// the current agent and its queue is not paused.
fn dispatch_next(hub: &Arc<Hub>, proxy: &Proxy, s: Session) {
    if s.paused.get_untracked().is_some()
        || s.busy.get_untracked()
        || s.restoring.get_untracked()
        || hub.current().is_none()
    {
        return;
    }
    let Some(id) = s.id.get_untracked() else {
        return;
    };
    let Some(next) = s.queue.with_untracked(|q| q.first().cloned()) else {
        return;
    };
    s.queue.update(|q| drop(q.remove(0)));
    let mut prompt = vec![rich_acp::ContentBlock::text(&next.text)];
    prompt.extend(next.links);
    let request = PromptRequest::new(id, prompt);
    hub.touch(&request.session_id, Some(&next.text));
    start_turn(hub, proxy, s, next.text, request, false);
}

/// Alt+Q: queue the draft as a follow-up of `s`, sent once the turns
/// before it end normally. With nothing typed, resume a paused queue.
/// With nothing running or queued, it is sent at once.
fn enqueue(hub: &Arc<Hub>, ui: Ui, s: Session, cx: &mut Ctx) {
    let text = s.prompt.get_untracked().trim_end().to_string();
    if text.trim().is_empty() {
        if s.queue.with_untracked(Vec::is_empty) {
            s.notice("[muted]Nothing to queue: write a prompt, then Alt+Q.[/]");
        } else {
            resume_queue(hub, ui, s, cx);
        }
        return;
    }
    let idle = !s.busy.get_untracked() && s.id.with_untracked(Option::is_some);
    let nothing_waits = s.queue.with_untracked(Vec::is_empty) && s.paused.get_untracked().is_none();
    if idle && nothing_waits && ui.link.get_untracked() == Link::Ready {
        return send(hub, ui, s, &text, cx);
    }
    // The files are named now, as the prompt would name them now.
    let links = prompt_request(SessionId::from(""), &text, &hub.cwd).prompt[1..].to_vec();
    s.queue.update(|q| q.push(Queued { text, links }));
    s.prompt.set(String::new());
}

/// Resumes `s`'s paused queue: its next prompt goes when the session is
/// ready.
fn resume_queue(hub: &Arc<Hub>, ui: Ui, s: Session, cx: &mut Ctx) {
    if ui.link.get_untracked() != Link::Ready {
        s.notice("[warning]The agent is not connected:[/] the queue waits. Ctrl+R restarts it.");
        return;
    }
    s.paused.set(None);
    dispatch_next(hub, &cx.proxy(), s);
}

/// F5: `s`'s queue, to reorder, remove, edit (back in the prompt) or
/// resume.
fn queue_list(cx: &mut Ctx, hub: &Arc<Hub>, ui: Ui, s: Session) {
    if s.queue.with_untracked(Vec::is_empty) {
        s.notice("[muted]Nothing queued: Alt+Q queues the prompt you are writing.[/]");
        return;
    }
    let picked = signal(0usize);
    let hub = hub.clone();
    cx.modal(Size::Percent(80), Size::Percent(60), move || {
        let state = text(move || match s.paused.get() {
            Some(why) => format!(
                "[b][warning]Paused:[/][/] {}. [muted]r resumes; nothing is sent until then.[/]",
                markup(&why)
            ),
            None if s.busy.get() => {
                "[muted]Sent one at a time, after the running turn.[/]".to_string()
            }
            None => "[muted]Sent one at a time.[/]".to_string(),
        });
        let rows = list(
            move || {
                s.queue.with(|q| {
                    q.iter()
                        .enumerate()
                        .map(|(i, item)| format!("{}. {}", i + 1, markup(&first_line(&item.text))))
                        .collect()
                })
            },
            picked,
        )
        .autofocus()
        .flex(1);
        let shift = move |by: isize| {
            let at = picked.get_untracked();
            let len = s.queue.with_untracked(Vec::len);
            let to = at as isize + by;
            if to < 0 || to as usize >= len {
                return;
            }
            s.queue.update(|q| q.swap(at, to as usize));
            picked.set(to as usize);
        };
        let hub = hub.clone();
        column([
            state.auto(),
            rows,
            label(
                "[muted]K/J move up or down · d remove · e edit (back in the prompt) · r resume · \
                 Esc close[/]",
            )
            .fixed(1),
        ])
        .padding(0, 1)
        .panel(&format!("Queued · {}", markup(&s.title.get_untracked())))
        .on_key("K shift+up alt+up", move |_| shift(-1))
        .on_key("J shift+down alt+down", move |_| shift(1))
        .on_key("d delete", move |cx| {
            let at = picked.get_untracked();
            s.queue.update(|q| {
                if at < q.len() {
                    q.remove(at);
                }
            });
            let len = s.queue.with_untracked(Vec::len);
            if len == 0 {
                s.paused.set(None);
                return cx.pop();
            }
            picked.set(at.min(len - 1));
        })
        .on_key("e", move |cx| {
            if !s.prompt.with_untracked(|p| p.trim().is_empty()) {
                s.notice(
                    "[warning]The prompt holds a draft:[/] send or clear it to edit a queued one.",
                );
                return cx.pop();
            }
            let at = picked.get_untracked();
            let Some(item) = s.queue.with_untracked(|q| q.get(at).cloned()) else {
                return;
            };
            s.queue.update(|q| drop(q.remove(at)));
            s.prompt.set(item.text);
            cx.pop();
        })
        .on_key("r", move |cx| {
            cx.pop();
            resume_queue(&hub, ui, s, cx);
        })
        .on_key("escape q f5", |cx| cx.pop())
    });
}

/// The first line of `text`, cut to 80 characters.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    let mut cut: String = line.chars().take(80).collect();
    if line.chars().count() > 80 || text.lines().count() > 1 {
        cut.push('…');
    }
    reveal(&cut)
}

/// Shift+Tab: the next of the modes it steps through (the session's
/// first, plan mode, and those picked with Alt+M), in the agent's order,
/// round to the first. A mode never picked is not stepped into: it may
/// stop the agent asking, so it is chosen with Alt+M, which says what each
/// does.
fn next_mode(hub: &Arc<Hub>, s: Session, cx: &mut Ctx) {
    let cycle = s.cycle.get_untracked();
    let modes: Vec<rich_acp::SessionMode> = s
        .modes
        .get_untracked()
        .into_iter()
        .filter(|m| cycle.contains(&m.id.0))
        .collect();
    if modes.len() < 2 {
        let more = s.modes.with_untracked(Vec::len) > modes.len();
        s.notice(if more {
            "[muted]Shift+Tab steps through the modes you have used: Alt+M picks another, and \
             says what each does.[/]"
        } else {
            "[muted]This agent offers no modes to switch between.[/]"
        });
        return;
    }
    let current = s.mode.get_untracked();
    let at = modes
        .iter()
        .position(|m| Some(&m.id.0) == current.as_ref())
        .map_or(0, |i| (i + 1) % modes.len());
    set_mode(hub, s, modes[at].id.clone(), false, cx);
}

/// Alt+M: the session's modes, with what each does; the one picked is
/// asked for.
fn choose_mode(hub: &Arc<Hub>, s: Session, cx: &mut Ctx) {
    let modes = s.modes.get_untracked();
    if modes.is_empty() {
        s.notice("[muted]This agent offers no modes.[/]");
        return;
    }
    let current = s.mode.get_untracked();
    let items: Vec<String> = modes
        .iter()
        .map(|m| {
            let mark = if Some(&m.id.0) == current.as_ref() {
                "●"
            } else {
                " "
            };
            let mut item = format!(
                "{mark} {}",
                markup(&crate::session::mode_name(&modes, &m.id.0))
            );
            if let Some(about) = m.description.as_deref().filter(|d| !d.trim().is_empty()) {
                item.push_str(&format!(
                    " [muted]· {}[/]",
                    markup(&clean(about).replace('\n', " "))
                ));
            }
            item
        })
        .collect();
    let hub = hub.clone();
    cx.pick("Mode", Origin::Center, items, move |i, cx| {
        set_mode(&hub, s, modes[i].id.clone(), true, cx)
    });
}

/// Asks the agent to put `s` in mode `id` (`session/set_mode`), and shows
/// it once the agent agrees; a refusal is a notice. A mode `picked` by
/// hand joins those Shift+Tab steps through.
fn set_mode(hub: &Arc<Hub>, s: Session, id: rich_acp::SessionModeId, picked: bool, cx: &mut Ctx) {
    let Some(session_id) = s.id.get_untracked() else {
        s.notice("[warning]The session has not opened yet.[/]");
        return;
    };
    if s.mode.get_untracked().as_ref() == Some(&id.0) {
        return;
    }
    let name = markup(
        &s.modes
            .with_untracked(|m| crate::session::mode_name(m, &id.0)),
    );
    let (hub, proxy) = (hub.clone(), cx.proxy());
    let generation = hub.generation();
    thread::spawn(move || {
        let Some(connection) = hub.connection_at(generation) else {
            return;
        };
        let result = connection
            .set_session_mode(rich_acp::SetSessionModeRequest::new(session_id, id.clone()))
            .map_err(|e| control_error(&e));
        on_current(&hub, &proxy, generation, move || match result {
            Ok(_) => {
                if picked {
                    s.picked_mode(&id.0);
                }
                s.mode.set(Some(id.0));
                s.notice(format!("[muted]Now in {name} mode.[/]"));
            }
            Err(e) => s.notice(format!(
                "[error]The mode did not change to {name}:[/] {}",
                markup(&e)
            )),
        });
    });
}

/// The most sessions the reopen list shows.
const REOPEN_SHOWN: usize = 20;

/// Ctrl+O: the sessions of this agent in this workspace, most recent
/// first; the one picked opens in a tab of its own (or its tab, when it is
/// open already), with `session/load`.
fn reopen_list(
    cx: &mut Ctx,
    ui: Ui,
    hub: &Arc<Hub>,
    focus_prompt: impl Fn(&mut Ctx) + Clone + 'static,
) {
    let can_load = hub.can_load.load(Ordering::SeqCst);
    if hub.store.is_none() {
        ui.current()
            .notice("[warning]No session store:[/] Cornacai keeps no sessions in this run.");
        return;
    }
    let mut stored = hub.stored();
    stored.truncate(REOPEN_SHOWN);
    if stored.is_empty() {
        ui.current()
            .notice("[muted]No earlier sessions of this agent in this workspace.[/]");
        return;
    }
    let now = now();
    let items: Vec<String> = stored
        .iter()
        .map(|s| {
            let title = if s.title.is_empty() {
                "untitled".to_string()
            } else {
                markup(&s.title)
            };
            format!(
                "{title} [muted]· {} · {}[/]",
                ago(s.last_used, now),
                markup(&s.id)
            )
        })
        .collect();
    let hub = hub.clone();
    cx.pick("Reopen a session", Origin::Center, items, move |i, cx| {
        let chosen = &stored[i];
        let id = SessionId::from(chosen.id.as_str());
        let open_at = ui.sessions.with_untracked(|sessions| {
            sessions
                .iter()
                .position(|s| s.id.with_untracked(|own| own.as_ref() == Some(&id)))
        });
        if let Some(at) = open_at {
            ui.active.set(at);
        } else {
            let key = ui.next_key.get_untracked();
            ui.next_key.set(key + 1);
            let session = Session::new(key);
            ui.sessions.update(|s| s.push(session));
            ui.active.set(ui.sessions.with_untracked(Vec::len) - 1);
            let proxy = cx.proxy();
            let generation = hub.generation();
            // An agent that cannot replay the session: Cornacai's own
            // record of it, over a new session.
            let open = if can_load {
                Open::Load(id)
            } else {
                if !show_kept(&hub, session, id.as_str()) {
                    session.notice(
                        "[warning]This agent cannot reopen sessions[/] (it does not offer \
                         session/load), and Cornacai kept no record of this one: a new \
                         session is open instead.",
                    );
                }
                if !chosen.title.is_empty() {
                    session.title.set(chosen.title.clone());
                }
                Open::New
            };
            let hub = hub.clone();
            thread::spawn(move || open_session(&hub, &proxy, ui, generation, session, open));
        }
        let _ = cx.after(Duration::ZERO, focus_prompt.clone());
    });
}

/// Which tool calls the activity list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Show {
    All,
    Running,
    Failed,
    Asking,
}

/// The activity list's filters, in order, with their keys' words.
const SHOWS: [(Show, &str); 4] = [
    (Show::All, "all"),
    (Show::Running, "running"),
    (Show::Failed, "failed"),
    (Show::Asking, "asking you"),
];

impl Show {
    fn takes(self, call: &ToolCall, asking: &std::collections::HashSet<String>) -> bool {
        match self {
            Show::All => true,
            Show::Running => matches!(
                call.status,
                ToolCallStatus::Pending | ToolCallStatus::InProgress
            ),
            Show::Failed => call.status == ToolCallStatus::Failed,
            Show::Asking => asking.contains(&call.tool_call_id.0),
        }
    }
}

/// `s`'s tool calls, by entry, as they are now (subscribing).
fn tools_of(s: Session) -> Vec<(usize, ToolCall)> {
    s.entries.with(|entries| {
        entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| match entry {
                Entry::Tool { call, .. } => Some((i, call.get())),
                _ => None,
            })
            .collect()
    })
}

/// The entry of `s`'s last tool call.
fn last_tool(s: Session) -> Option<usize> {
    s.entries.with_untracked(|entries| {
        entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::Tool { .. }))
    })
}

/// A tool call's status, as a mark and as words.
fn status_of(status: &ToolCallStatus) -> (&'static str, &'static str) {
    match status {
        ToolCallStatus::Pending => ("[muted]○[/]", "pending"),
        ToolCallStatus::InProgress => ("[warning]◌[/]", "running"),
        ToolCallStatus::Completed => ("[success]✓[/]", "done"),
        ToolCallStatus::Failed => ("[error]✗[/]", "failed"),
        _ => ("[muted]?[/]", "status unknown"),
    }
}

/// F3: the session's tool calls, live, filtered by status, without
/// opening a card or moving the transcript. Enter goes to the one picked
/// (it is selected, and brought to the top), `i` inspects it.
fn activity(cx: &mut Ctx, s: Session) {
    let show = signal(Show::All);
    let picked = signal(0usize);
    let shown = move || -> Vec<(usize, ToolCall)> {
        let asking = s.asking.get();
        let show = show.get();
        tools_of(s)
            .into_iter()
            .filter(|(_, call)| show.takes(call, &asking))
            .collect()
    };
    let title = format!("Activity · {}", markup(&s.title.get_untracked()));
    cx.modal(Size::Percent(85), Size::Percent(70), move || {
        let filters = text(move || {
            let asking = s.asking.get();
            let tools = tools_of(s);
            SHOWS
                .iter()
                .enumerate()
                .map(|(n, (which, word))| {
                    let count = tools
                        .iter()
                        .filter(|(_, c)| which.takes(c, &asking))
                        .count();
                    let face = format!("{} {word} ({count})", n + 1);
                    if *which == show.get() {
                        format!("[selection] {face} [/]")
                    } else {
                        format!(" {face} ")
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        });
        let rows = list(
            move || {
                let asking = s.asking.get();
                let rows: Vec<String> = shown()
                    .iter()
                    .map(|(_, call)| {
                        let (mark, _) = status_of(&call.status);
                        let cwd = CWD.with(|c| c.borrow().clone());
                        let mut row = format!(
                            "{mark} [b]{}[/] {}",
                            tool_verb(&call.kind),
                            markup(&tool_target(call, &cwd))
                        );
                        let line = summary(call, s.took(&call.tool_call_id.0));
                        if !line.is_empty() {
                            row.push_str(&format!(" [muted]· {}[/]", markup(&line)));
                        }
                        if asking.contains(&call.tool_call_id.0) {
                            row.push_str(" [b][warning]asking you[/][/]");
                        }
                        row
                    })
                    .collect();
                if rows.is_empty() {
                    vec!["[muted]No tool call here.[/]".to_string()]
                } else {
                    rows
                }
            },
            picked,
        )
        .autofocus()
        .flex(1);
        let go = move |cx: &mut Ctx, look: bool| {
            let rows = shown();
            let Some((entry, _)) = rows.get(picked.get_untracked()) else {
                return;
            };
            let entry = *entry;
            s.selected.set(Some(entry));
            cx.pop();
            if look {
                inspect(cx, s, entry);
            } else {
                s.reveal.set(Some(entry));
            }
        };
        let mut root = column([
            filters.fixed(1),
            rows,
            label("[muted]1–4 or Tab filter · Enter go to it · i inspect it · Esc close[/]")
                .fixed(1),
        ])
        .padding(0, 1)
        .panel(&title)
        .on_key("enter", move |cx| go(cx, false))
        .on_key("i", move |cx| go(cx, true))
        .on_key("tab", move |_| {
            let at = SHOWS
                .iter()
                .position(|(w, _)| *w == show.get_untracked())
                .unwrap_or(0);
            show.set(SHOWS[(at + 1) % SHOWS.len()].0);
            picked.set(0);
        })
        .on_key("escape q f3", |cx| cx.pop());
        for (n, (which, _)) in SHOWS.iter().enumerate() {
            let which = *which;
            root = root.on_key(&(n + 1).to_string(), move |_| {
                show.set(which);
                picked.set(0);
            });
        }
        root
    });
}

/// A row of a tool call's detail view.
enum Detail {
    /// One line of markup.
    Line(String),
    /// A diff, its old and new text, and its height.
    Diff(String, String, u16),
}

/// Pretty JSON's lines, escaped.
fn json_lines(value: &serde_json::Value) -> Vec<Detail> {
    serde_json::to_string_pretty(value)
        .unwrap_or_default()
        .lines()
        .map(|line| Detail::Line(markup(&reveal(&clean(line)))))
        .collect()
}

/// Everything Cornacai holds of tool call `call`, row by row: its
/// arguments, each content block whole (text, every hunk of each diff,
/// terminal output as last read), and its raw output, each headed by what
/// it is and how much of it is here.
fn detail_rows(s: Session, call: &ToolCall) -> Vec<Detail> {
    let cwd = CWD.with(|c| c.borrow().clone());
    let mut rows = Vec::new();
    let head = |rows: &mut Vec<Detail>, text: String| {
        if !rows.is_empty() {
            rows.push(Detail::Line(String::new()));
        }
        rows.push(Detail::Line(text));
    };
    let lines = |rows: &mut Vec<Detail>, text: &str| {
        rows.extend(
            reveal(text)
                .lines()
                .map(|line| Detail::Line(rich_intuituive::rich::markup::escape(line))),
        );
    };
    if let Some(input) = &call.raw_input {
        head(
            &mut rows,
            "[b]Arguments[/] [muted]· as the agent sent them[/]".into(),
        );
        rows.extend(json_lines(input));
    }
    for content in &call.content {
        match content {
            ToolCallContent::Content(wrapped) => {
                let text = crate::session::chunk_text(&wrapped.content);
                head(
                    &mut rows,
                    format!(
                        "[b]Output[/] [muted]· {} lines: all the agent sent (it may have shortened \
                         it itself; the protocol does not say)[/]",
                        text.lines().count()
                    ),
                );
                lines(&mut rows, &text);
            }
            ToolCallContent::Diff(diff) => {
                let old = diff.old_text.clone().unwrap_or_default();
                let (added, removed) = diff_size(&old, &diff.new_text);
                let what = if diff.old_text.is_none() {
                    "a new file"
                } else {
                    "every hunk"
                };
                head(
                    &mut rows,
                    format!(
                        "[b]{}[/] [muted]· {what}, +{added} −{removed}[/]",
                        markup(&display(&diff.path, &cwd))
                    ),
                );
                let height = (old.lines().count() + diff.new_text.lines().count()).clamp(3, 40) + 1;
                rows.push(Detail::Diff(old, diff.new_text.clone(), height as u16));
            }
            ToolCallContent::Terminal(terminal) => {
                let id = &terminal.terminal_id.0;
                let out = s.terminals.with(|t| t.get(id).cloned());
                let cut = s.cut.with(|c| c.contains(id));
                match out {
                    None => head(
                        &mut rows,
                        "[b]Terminal[/] [muted]· running, no output read yet[/]".into(),
                    ),
                    Some(out) => {
                        head(
                            &mut rows,
                            format!(
                                "[b]Terminal[/] [muted]· {} lines, as the agent last read them[/]",
                                out.lines().count()
                            ),
                        );
                        if cut {
                            rows.push(Detail::Line(
                                "[warning]Its start is gone:[/] the terminal kept only its last \
                                 bytes (the agent's output limit), so no fuller output exists."
                                    .into(),
                            ));
                        }
                        lines(&mut rows, &out);
                    }
                }
            }
            other => head(
                &mut rows,
                format!("[muted]{} content: not shown here[/]", markup(other.kind())),
            ),
        }
    }
    if let Some(output) = &call.raw_output {
        head(
            &mut rows,
            "[b]Raw output[/] [muted]· as the agent sent it[/]".into(),
        );
        rows.extend(json_lines(output));
    }
    if rows.is_empty() {
        rows.push(Detail::Line("[muted](nothing yet)[/]".into()));
    }
    rows
}

/// F4, or `i` in the activity list: entry `i`'s tool call, whole, in a
/// view that builds only the rows it shows, so a long output costs a
/// screenful. It follows the call as it updates.
fn inspect(cx: &mut Ctx, s: Session, i: usize) {
    let Some(call) = s.entries.with_untracked(|e| match e.get(i) {
        Some(Entry::Tool { call, .. }) => Some(*call),
        _ => None,
    }) else {
        return;
    };
    cx.modal(Size::Percent(90), Size::Percent(85), move || {
        let head = text(move || {
            call.with(|c| {
                let (mark, words) = status_of(&c.status);
                format!(
                    "{mark} [muted]{}[/] [b]{}[/] [muted]· {words}[/]",
                    markup(c.kind.as_str()),
                    markup(&c.title.replace('\n', " "))
                )
            })
        });
        // Built again when anything `detail_rows` shows changes.
        let key = move || {
            call.with(|c| {
                s.terminals
                    .with(|t| s.cut.with(|cut| detail_key(c, t, cut)))
            })
        };
        let body = rich_intuituive::keyed(key, move |_| {
            let rows = Rc::new(call.with_untracked(|c| detail_rows(s, c)));
            let (count, heights, build) = (rows.clone(), rows.clone(), rows);
            scroll_virtual(
                move || count.len(),
                move |i| match &heights[i] {
                    Detail::Line(_) => 1,
                    Detail::Diff(_, _, h) => *h,
                },
                move |i| match &build[i] {
                    Detail::Line(line) => label(line.clone()),
                    Detail::Diff(old, new, h) => diff_view_with(
                        signal(old.clone()),
                        signal(new.clone()),
                        DiffOptions::new().context(3).reveal_with(reveal_line),
                    )
                    .fixed(*h),
                },
            )
            .autofocus()
        })
        .flex(1);
        column([
            head.auto(),
            body,
            label("[muted]↑↓ PgUp/PgDn Home/End scroll · Esc close[/]").fixed(1),
        ])
        .padding(0, 1)
        .panel("Tool call")
        .on_key("escape q f4", |cx| cx.pop())
    });
}

/// A plan entry's state as a step of the checklist.
fn step_state(status: &PlanEntryStatus) -> StepState {
    match status {
        PlanEntryStatus::Completed => StepState::Done,
        PlanEntryStatus::InProgress => StepState::Current,
        _ => StepState::Pending,
    }
}

/// The widest a conversation's prose is drawn, in columns: past it a
/// line is too long to read back, however wide the terminal.
const MEASURE: u16 = 100;

/// `node` no wider than [`MEASURE`], at the left of the room.
fn measured(node: Node) -> Node {
    let wide = || screen_size().0 > MEASURE + 4;
    row([
        node.size_with(move || {
            if wide() {
                Size::Fixed(MEASURE)
            } else {
                Size::Flex(1)
            }
        }),
        label("").size_with(move || {
            if wide() {
                Size::Flex(1)
            } else {
                Size::Fixed(0)
            }
        }),
    ])
    .auto()
}

/// `node` with one blank row above it: the gap between two blocks of a
/// conversation.
fn spaced(node: Node) -> Node {
    column([label("").fixed(1), node.auto()]).auto()
}

/// Entry `i` of `s`'s conversation.
fn entry_view(s: Session, i: usize) -> Node {
    let Some(entry) = s.entries.with_untracked(|e| e.get(i).cloned()) else {
        return label("");
    };
    match entry {
        Entry::User {
            text,
            mentions,
            host,
        } => {
            let from = if host {
                "[muted]From the host program:[/]\n"
            } else {
                ""
            };
            let mut shown = format!("{from}[b][primary]❯[/][/] {}", markup(&text));
            if !mentions.is_empty() {
                shown.push_str(&format!(
                    "\n  [muted]with {}[/]",
                    mentions
                        .iter()
                        .map(|m| format!("@{}", markup(m)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            spaced(measured(label(shown)))
        }
        Entry::Agent { doc, .. } => spaced(measured(
            markdown(doc).source_filter(crate::links::safe_links),
        )),
        Entry::Thought { doc, open, .. } => collapsible_with(
            || "[i][muted]Thinking[/][/]".to_string(),
            open,
            markdown(doc)
                .source_filter(crate::links::safe_links)
                .style("muted"),
        )
        .summary(move || {
            let width = usize::from(screen_size().0.min(MEASURE));
            doc.with(|d| last_line(d, width.saturating_sub(8).max(20)))
        }),
        Entry::Tool { call, open } => tool_view(s, i, call, open),
        Entry::Notice(markup) => label(markup).style("muted"),
        Entry::Kept(line) => label(format!("  [muted]{}[/]", markup(&line))),
        Entry::Reads(reads) => {
            const SHOWN: usize = 8;
            let mut line = format!(
                "Read through Cornacai: {}",
                reads[..reads.len().min(SHOWN)].join(", ")
            );
            if reads.len() > SHOWN {
                line.push_str(&format!(" and {} more", reads.len() - SHOWN));
            }
            label(line).style("muted")
        }
    }
}

/// The last non-empty line of `text`, cut to `width` characters: plain
/// text, as a collapsible's summary is.
fn last_line(text: &str, width: usize) -> String {
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    let mut cut: String = line.chars().take(width).collect();
    if line.chars().count() > width {
        cut.push('…');
    }
    reveal(&cut)
}

/// The verb a tool call's card starts with, from its kind.
pub(crate) fn tool_verb(kind: &ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => "Read",
        ToolKind::Edit => "Edit",
        ToolKind::Delete => "Delete",
        ToolKind::Move => "Move",
        ToolKind::Search => "Search",
        ToolKind::Execute => "Run",
        ToolKind::Think => "Think",
        ToolKind::Fetch => "Fetch",
        ToolKind::SwitchMode => "Switch mode",
        _ => "Tool",
    }
}

/// What a tool call acts on, after its verb: the command it runs, else
/// the agent's title without the verb it repeats ("Read src/main.rs",
/// "Reading src/main.rs" and "`src/main.rs`" all give `src/main.rs`),
/// else its first file. Plain text, on one line.
pub(crate) fn tool_target(call: &ToolCall, cwd: &Path) -> String {
    if let (ToolKind::Execute, Some(command)) = (&call.kind, ask::command_text(call)) {
        return reveal(command.lines().next().unwrap_or(""));
    }
    // A change names its files itself.
    let changed: Vec<String> = call
        .content
        .iter()
        .filter_map(|content| match content {
            ToolCallContent::Diff(diff) => Some(reveal(&display(&diff.path, cwd))),
            _ => None,
        })
        .collect();
    match changed.as_slice() {
        [] => {}
        [one] => return one.clone(),
        [first, rest @ ..] => return format!("{first} and {} more", rest.len()),
    }
    let title = clean(&call.title).replace(['\n', '`'], " ");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let verb = tool_verb(&call.kind).to_lowercase();
    let stem = verb.trim_end_matches('e');
    let rest = match title.split_once(' ') {
        Some((first, rest)) => {
            let first = first.to_lowercase();
            let first = first.trim_end_matches(':');
            let repeats = first == verb
                || first == format!("{stem}ing")
                || first == format!("{verb}ning")
                || first == format!("{verb}s")
                || (call.kind == ToolKind::Execute && matches!(first, "execute" | "executing"));
            if repeats {
                rest.to_string()
            } else {
                title.clone()
            }
        }
        None if title.to_lowercase() == verb => String::new(),
        None => title.clone(),
    };
    if !rest.trim().is_empty() {
        return reveal(rest.trim());
    }
    match call.locations.first() {
        Some(location) => reveal(&display(&location.path, cwd)),
        None => String::new(),
    }
}

/// A duration in a few characters: `0.4 s`, `12 s`, `3m 05s`.
fn duration_words(took: Duration) -> String {
    let secs = took.as_secs_f64();
    if secs < 10.0 {
        format!("{secs:.1} s")
    } else if secs < 60.0 {
        format!("{secs:.0} s")
    } else {
        format!("{}m {:02}s", took.as_secs() / 60, took.as_secs() % 60)
    }
}

/// `n` and a noun, singular for one.
fn count_of(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A tool call's text output, joined.
fn output_of(call: &ToolCall) -> Option<String> {
    let parts: Vec<&str> = call
        .content
        .iter()
        .filter_map(|content| match content {
            ToolCallContent::Content(wrapped) => wrapped.content.as_text(),
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The exit status a tool call's raw output carries, if it names one.
fn exit_code(call: &ToolCall) -> Option<i64> {
    let output = call.raw_output.as_ref()?;
    ["exit_code", "exitCode", "exit_status", "exitStatus", "code"]
        .iter()
        .find_map(|key| output.get(key).and_then(serde_json::Value::as_i64))
}

/// A closed tool call's one line (plain text): what came of it, by kind.
/// A read says how many lines, a search how many matches, a command its
/// exit status and how long it took, an edit the size of its change.
/// `took` is how long the call ran, once it has ended.
fn summary(call: &ToolCall, took: Option<Duration>) -> String {
    let ended = matches!(
        call.status,
        ToolCallStatus::Completed | ToolCallStatus::Failed
    );
    let mut parts: Vec<String> = Vec::new();
    let diffs: Vec<&rich_acp::Diff> = call
        .content
        .iter()
        .filter_map(|content| match content {
            ToolCallContent::Diff(diff) => Some(diff),
            _ => None,
        })
        .collect();
    let output = output_of(call);
    let lines = |text: &str| text.lines().filter(|l| !l.trim().is_empty()).count();
    if !diffs.is_empty() {
        // The size of the change, from its hunks; the header names the file.
        let (mut added, mut removed) = (0, 0);
        for diff in &diffs {
            let (a, r) = diff_size(diff.old_text.as_deref().unwrap_or(""), &diff.new_text);
            added += a;
            removed += r;
        }
        if diffs.iter().all(|d| d.old_text.is_none()) {
            parts.push("new file".to_string());
        }
        parts.push(format!("+{added} −{removed}"));
    } else {
        match (&call.kind, &output) {
            (ToolKind::Read, Some(text)) => {
                parts.push(count_of(text.lines().count(), "line", "lines"))
            }
            (ToolKind::Search, Some(text)) => parts.push(match lines(text) {
                0 => "no matches".to_string(),
                n => count_of(n, "match", "matches"),
            }),
            (ToolKind::Search, None) if ended => parts.push("no matches".to_string()),
            (ToolKind::Execute, _) => {
                if let Some(code) = exit_code(call) {
                    parts.push(format!("exit {code}"));
                }
                if let Some(text) = &output {
                    parts.push(count_of(text.lines().count(), "line", "lines"));
                }
            }
            (ToolKind::Think | ToolKind::SwitchMode, _) => {}
            (_, Some(text)) => parts.push(count_of(text.lines().count(), "line", "lines")),
            _ => {}
        }
    }
    // How long it took: always for a command, else when it was long.
    if let Some(took) = took
        && (call.kind == ToolKind::Execute || took >= Duration::from_secs(1))
    {
        parts.push(duration_words(took));
    }
    parts.join(" · ")
}

/// A tool call: one folded line (its verb, what it acts on, and what came
/// of it), its title and status following updates.
fn tool_view(s: Session, i: usize, call: Signal<ToolCall>, open: Signal<bool>) -> Node {
    // Built again only when its content changes: a status or title update
    // leaves the body as it is.
    let body =
        rich_intuituive::keyed(move || call.with(fingerprint), move |_| tool_body(s, call)).auto();
    let id = call.with_untracked(|c| c.tool_call_id.0.clone());
    let result = {
        let id = id.clone();
        move || {
            let line = call.with(|c| summary(c, s.took(&id)));
            let stopped = call.with(|c| {
                matches!(
                    c.status,
                    ToolCallStatus::Pending | ToolCallStatus::InProgress
                )
            });
            let mut parts = Vec::new();
            if !line.is_empty() {
                parts.push(line);
            }
            if let Some(why) = s.stopped_why(&id).filter(|_| stopped) {
                parts.push(format!("stopped: {why}"));
            }
            if let Some(why) = s.asks.with(|a| a.unasked.get(&id).cloned()) {
                parts.push(why);
            }
            parts.join(" · ")
        }
    };
    collapsible_with(
        move || {
            let mark = if s.selected.get() == Some(i) {
                "[b][primary]▶[/][/] "
            } else {
                ""
            };
            let cwd = CWD.with(|c| c.borrow().clone());
            // The header keeps to its share of the row, so what came of
            // the call still fits at its right.
            let room = usize::from(screen_size().0.clamp(40, 400)) * 6 / 10;
            call.with(|c| {
                format!(
                    "{mark}[b]{}[/] {}",
                    tool_verb(&c.kind),
                    markup(&cut_cells(&tool_target(c, &cwd), room))
                )
            })
        },
        open,
        body,
    )
    // One line a call: what came of it sits at the right, before its mark.
    .status({
        let id = id.clone();
        move || {
            let stopped = s.stopped_why(&id).is_some();
            // What the header leaves of the row, less the mark's cells.
            let columns = usize::from(screen_size().0.clamp(40, 400));
            let cwd = CWD.with(|c| c.borrow().clone());
            let header = call.with(|c| {
                tool_verb(&c.kind).chars().count() + tool_target(c, &cwd).chars().count()
            });
            let room = columns
                .saturating_sub(header.min(columns * 6 / 10) + 20)
                .max(columns * 3 / 10);
            let result = markup(&cut_cells(&result(), room));
            let with = |mark: &str| match result.as_str() {
                "" => mark.to_string(),
                result => format!("[muted]{result}[/] {mark}"),
            };
            match call.with(|c| c.status.clone()) {
                ToolCallStatus::Pending | ToolCallStatus::InProgress if stopped => {
                    Status::Markup(with("[muted]■[/]"))
                }
                ToolCallStatus::Pending => Status::Markup(with("[muted]pending[/]")),
                ToolCallStatus::InProgress => Status::Spinner("dots"),
                ToolCallStatus::Completed => Status::Markup(with("[success]✓[/]")),
                ToolCallStatus::Failed => Status::Markup(with("[error]✗ failed[/]")),
                _ => Status::Markup(with("")),
            }
        }
    })
    // The verb is the row's bold; what it acts on reads as text.
    .theme_styles([("collapsible.title", "none")])
}

/// A hash of everything [`detail_rows`] shows of `call`: its arguments,
/// each content block whole, its terminals' output as last read and
/// whether it was cut, and its raw output. Not its status or title, which
/// the view's head follows by itself.
fn detail_key(
    call: &ToolCall,
    terminals: &HashMap<String, String>,
    cut: &std::collections::HashSet<String>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    call.raw_input
        .as_ref()
        .map(ToString::to_string)
        .hash(&mut h);
    for content in &call.content {
        match content {
            ToolCallContent::Content(wrapped) => {
                (0u8, crate::session::chunk_text(&wrapped.content)).hash(&mut h);
            }
            ToolCallContent::Diff(diff) => {
                (1u8, &diff.path, &diff.old_text, &diff.new_text).hash(&mut h);
            }
            ToolCallContent::Terminal(terminal) => {
                let id = &terminal.terminal_id.0;
                (2u8, id, terminals.get(id), cut.contains(id)).hash(&mut h);
            }
            other => (3u8, other.kind()).hash(&mut h),
        }
    }
    call.raw_output
        .as_ref()
        .map(ToString::to_string)
        .hash(&mut h);
    h.finish()
}

/// What a tool call's body is built from, cheaply: how many blocks of
/// each kind, and how long their text. Equal for a status or title update.
fn fingerprint(call: &ToolCall) -> Vec<(u8, usize)> {
    call.content
        .iter()
        .map(|content| match content {
            ToolCallContent::Content(wrapped) => (0, wrapped.content.as_text().map_or(0, str::len)),
            ToolCallContent::Diff(diff) => (
                1,
                diff.new_text.len() + diff.old_text.as_ref().map_or(0, String::len),
            ),
            ToolCallContent::Terminal(terminal) => (2, terminal.terminal_id.0.len()),
            _ => (3, 0),
        })
        .chain(
            call.raw_input
                .as_ref()
                .and_then(|i| i.get("command"))
                .and_then(|c| c.as_str())
                .map(|c| (4, c.len())),
        )
        .collect()
}

/// The largest pair of texts whose size is counted from its hunks.
const SIZED_BYTES: usize = 1 << 20;

/// The lines a change adds and removes, counted from its hunks (the line
/// diff the review draws): three lines changed in a long file are three,
/// wherever they are. A pair too large to diff cheaply is counted roughly.
fn diff_size(old: &str, new: &str) -> (usize, usize) {
    if old.len() + new.len() > SIZED_BYTES {
        return rough_size(old, new);
    }
    rich_ext::diff::engine::TextDiff::new(old, new).stats()
}

/// A rough size for texts too large to diff: the lines between their
/// common head and tail.
fn rough_size(old: &str, new: &str) -> (usize, usize) {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (new.len() - head - tail, old.len() - head - tail)
}

/// `text` with its first letter in capitals.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The most lines of a tool's output shown.
const OUTPUT_LINES: usize = 40;

/// What an open tool call shows: its output, its diffs, its terminals.
fn tool_body(s: Session, call: Signal<ToolCall>) -> Node {
    let cwd = CWD.with(|c| c.borrow().clone());
    let content = call.with_untracked(|c| c.content.clone());
    let mut nodes = Vec::new();
    let id = call.with_untracked(|c| c.tool_call_id.0.clone());
    let note = move || s.asks.with(|a| a.unasked.get(&id).cloned());
    let shown = note.clone();
    nodes.push(
        text(move || {
            note()
                .map(|why| format!("[warning]{}[/]", markup(&capitalised(&why))))
                .unwrap_or_default()
        })
        .auto()
        .shown_when(move || shown().is_some()),
    );
    if let Some(command) = call.with_untracked(ask::command_text) {
        nodes.push(label(format!("[b]$[/] {}", markup(&command))).auto());
    }
    for item in content {
        match item {
            ToolCallContent::Content(wrapped) => {
                let text = crate::session::chunk_text(&wrapped.content);
                nodes.push(label(tail(&text)).auto());
            }
            ToolCallContent::Diff(diff) => {
                let old = diff.old_text.unwrap_or_default();
                let rows = (old.lines().count() + diff.new_text.lines().count()).clamp(3, 16) + 1;
                nodes.push(label(format!("[b]{}[/]", markup(&display(&diff.path, &cwd)))).auto());
                nodes.push(
                    diff_view_with(
                        signal(old),
                        signal(diff.new_text),
                        DiffOptions::new().context(2).reveal_with(reveal_line),
                    )
                    .fixed(rows as u16),
                );
            }
            ToolCallContent::Terminal(terminal) => {
                let id = terminal.terminal_id.0;
                nodes.push(
                    text(move || {
                        s.terminals.with(|t| match t.get(&id) {
                            Some(out) if !out.is_empty() => tail(out),
                            Some(_) => "[muted](no output)[/]".to_string(),
                            None => "[muted](running…)[/]".to_string(),
                        })
                    })
                    .auto(),
                );
            }
            other => nodes.push(label(format!("[muted][{}][/]", markup(other.kind()))).auto()),
        }
    }
    if nodes.len() == 1 {
        nodes.push(label("[muted](nothing yet)[/]").auto());
    }
    column(nodes).auto().padding(0, 2)
}

/// `text`'s last [`OUTPUT_LINES`] lines, escaped, with a count of those
/// left out.
fn tail(text: &str) -> String {
    let text = reveal(text);
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= OUTPUT_LINES {
        return crate::clean::markup(&text);
    }
    let skipped = lines.len() - OUTPUT_LINES;
    format!(
        "[muted]… {skipped} lines above (F4 shows them all)[/]\n{}",
        rich_intuituive::rich::markup::escape(&lines[skipped..].join("\n"))
    )
}

/// Waits for the screen of `driver` to hold `text`, settling it; panics
/// with the screen after `timeout`. For tests.
pub(crate) fn wait_for(driver: &mut Driver, text: &str, timeout: Duration) {
    let start = Instant::now();
    loop {
        driver.settle();
        let screen = driver.screen().plain().join("\n");
        if screen.contains(text) {
            return;
        }
        assert!(
            start.elapsed() < timeout,
            "{text:?} never showed:\n{screen}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_refusal_is_never_a_method() {
        // Ten methods: nine are offered, and the choice after them is
        // "Not now", not the tenth.
        let methods: Vec<AuthMethod> = (0..10)
            .map(|i| {
                serde_json::from_value(
                    serde_json::json!({"id": format!("m{i}"), "name": format!("Method {i}")}),
                )
                .expect("a method")
            })
            .collect();
        let offered = methods.len().min(SIGN_IN_METHODS_SHOWN);
        assert_eq!(offered, 9);
        assert!(sign_in_choice(&methods, offered, None).is_none());
        assert!(sign_in_choice(&methods, offered, Some(9)).is_none());
        assert!(sign_in_choice(&methods, offered, Some(10)).is_none());
        assert_eq!(
            sign_in_choice(&methods, offered, Some(8)).map(|m| m.name),
            Some("Method 8".to_string())
        );
        // Two methods: index 2 is the refusal.
        assert!(sign_in_choice(&methods[..2], 2, Some(2)).is_none());
        assert!(sign_in_choice(&methods[..2], 2, Some(1)).is_some());
    }

    #[test]
    fn variables_that_change_what_runs_are_flagged() {
        for name in [
            "PATH",
            "path",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "GIT_SSH_COMMAND",
            "GIT_CONFIG_COUNT",
            "BASH_ENV",
            "ENV",
            "NODE_OPTIONS",
            "JAVA_TOOL_OPTIONS",
            "PYTHONPATH",
        ] {
            assert!(changes_what_runs(name), "{name}");
        }
        for name in ["HOME", "RUST_LOG", "CI", "LANG"] {
            assert!(!changes_what_runs(name), "{name}");
        }
    }

    /// Their size is bounded too, not only their number.
    #[test]
    fn updates_for_unknown_sessions_are_bounded_in_bytes() {
        let kept = Rc::new(std::cell::Cell::new(0));
        let held = kept.clone();
        let _app = App::new(move || {
            let ui = Ui::new();
            for n in 0..6 {
                let update: SessionNotification = serde_json::from_value(serde_json::json!({
                    "sessionId": format!("made-up-{n}"),
                    "update": {"sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "x".repeat(1 << 20)}}
                }))
                .unwrap();
                ui.route(update);
            }
            held.set(ui.orphans.with_untracked(Vec::len));
            label("")
        });
        // Four of 1 MiB and their envelopes are past 4 MiB.
        assert_eq!(kept.get(), 3);
    }

    /// Updates for sessions not open yet are kept for when they open, up
    /// to a bound: an agent cannot fill memory with made-up ids.
    #[test]
    fn updates_for_unknown_sessions_are_bounded() {
        let ui = Rc::new(RefCell::new(None));
        let held = ui.clone();
        let _app = App::new(move || {
            let ui = Ui::new();
            for n in 0..MAX_ORPHANS + 5 {
                let update: SessionNotification = serde_json::from_value(serde_json::json!({
                    "sessionId": format!("made-up-{n}"),
                    "update": {"sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "x"}}
                }))
                .unwrap();
                ui.route(update);
            }
            *held.borrow_mut() = Some((
                ui.orphans.with_untracked(Vec::len),
                ui.logs.with_untracked(Vec::len),
            ));
            label("")
        });
        assert_eq!(ui.borrow().unwrap(), (MAX_ORPHANS, 5));
    }

    #[test]
    fn a_workspace_at_the_root_is_warned_about() {
        let root = std::path::Path::new(if cfg!(windows) { "C:\\" } else { "/" });
        assert!(
            wide_workspace(root)
                .unwrap()
                .contains("the root of the file system")
        );
        assert_eq!(wide_workspace(&std::env::temp_dir().join("project")), None);
    }

    #[test]
    fn hints_say_keys_as_the_row_did() {
        assert_eq!(say_keys("ctrl+n"), "Ctrl+N");
        assert_eq!(say_keys("alt+enter"), "Alt+Enter");
        assert_eq!(say_keys("alt+n/alt+p"), "Alt+N/P");
        assert_eq!(say_keys("f2"), "F2");
        assert_eq!(say_keys("esc"), "Esc");
        assert_eq!(say_keys("]/n"), "]/n");
        assert_eq!(say_keys("A"), "A");
        assert_eq!(say_keys("ctrl++"), "Ctrl++");
    }

    #[test]
    fn the_detail_view_rebuilds_for_whatever_it_shows() {
        let mut call = ToolCall::default();
        call.raw_input = Some(serde_json::json!({"pattern": "a"}));
        let (terminals, cut) = (HashMap::new(), std::collections::HashSet::new());
        let key = |c: &ToolCall| detail_key(c, &terminals, &cut);
        let base = key(&call);
        // A raw output arriving, a non-command argument changing, an
        // output replaced by one of equal length: each shows, so rebuilds.
        let mut out = call.clone();
        out.raw_output = Some(serde_json::json!({"matches": 3}));
        assert_ne!(key(&out), base);
        let mut args = call.clone();
        args.raw_input = Some(serde_json::json!({"pattern": "b"}));
        assert_ne!(key(&args), base);
        let mut again = out.clone();
        again.raw_output = Some(serde_json::json!({"matches": 4}));
        assert_ne!(key(&again), key(&out));
        // A status change alone is the head's: no rebuild.
        let mut done = call.clone();
        done.status = ToolCallStatus::Completed;
        assert_eq!(key(&done), base);
    }

    #[test]
    fn a_changes_size_counts_the_lines_between_what_stayed() {
        assert_eq!(diff_size("a\nb\nc\n", "a\nX\nc\n"), (1, 1));
        assert_eq!(diff_size("", "a\nb\n"), (2, 0));
        assert_eq!(diff_size("a\nb\n", "a\nb\n"), (0, 0));
        assert_eq!(diff_size("a\nb\nc\n", "a\nc\n"), (0, 1));
    }

    #[test]
    fn a_failure_quotes_the_agents_error_not_its_stack_dump() {
        let said = [
            "starting",
            "Error: Claude Code cannot be launched inside another Claude Code session.",
            "Nested sessions share runtime resources and will crash all active sessions.",
            "To bypass this check, unset the CLAUDECODE environment variable.",
            "",
            "Error handling request {",
            "  code: -32603,",
            "}",
        ];
        let quoted = quoted_lines(&said);
        assert!(quoted[0].contains("cannot be launched inside another"));
        assert_eq!(quoted.len(), SAID_QUOTED);
        assert_eq!(
            quoted_lines(&["a", "b", "c", "d", "e"]),
            ["b", "c", "d", "e"]
        );
    }

    /// The hub owns the connection, and the connection owns the bridge:
    /// the bridge's reference back to the hub must not keep it (and the
    /// agent, its threads and terminals) alive once the app is gone.
    #[test]
    fn dropping_the_app_and_its_handle_frees_the_hub() {
        let wait = Duration::from_secs(10);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/stream.jsonl");
        let transcript = Transcript::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("cornacai-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let launch = Launch::Replay {
            transcript,
            timeout: Some(wait),
        };
        let (app, handle) = app(Options::new(launch, &dir));
        let mut driver = app.driver(100, 30);
        wait_for(&mut driver, "Prompt", wait);
        let start = std::time::Instant::now();
        while handle.connection().is_none() && start.elapsed() < wait {
            driver.settle();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(handle.connection().is_some(), "the agent never connected");
        let hub = Arc::downgrade(&handle.hub);
        drop(driver);
        drop(handle);
        let start = std::time::Instant::now();
        while hub.upgrade().is_some() && start.elapsed() < wait {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(hub.upgrade().is_none(), "the hub outlived the app");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
