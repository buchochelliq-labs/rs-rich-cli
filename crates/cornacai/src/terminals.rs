//! The agent's terminals (`terminal/*`): on pipes, with rs-rich-acp's
//! [`Terminals`], or, with the `pty` setting, each command on a PTY of its
//! own (rs-rich-embed's [`LocalPty`]), so programs that look for a
//! terminal colour their output and draw their progress as they would for
//! the user. A command whose PTY cannot be opened runs on pipes instead.
//!
//! What a command on a PTY writes is read as a terminal would show it, as
//! plain text: escape sequences (colour, cursor movement, titles) are
//! dropped, a carriage return starts its line again (a progress bar keeps
//! its last state), a backspace takes back a character. The agent reads
//! that text, kept to the request's `outputByteLimit` as on pipes.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use rich_acp::{
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalResponse, ReleaseTerminalResponse,
    RequestContext, RpcError, TerminalExitStatus, TerminalId, TerminalOptions,
    TerminalOutputResponse, TerminalRequest, Terminals, Workspace,
};
use rich_embed::{LocalPty, PtyHost};

/// The size of a command's PTY: columns, rows.
pub(crate) const PTY_SIZE: (u16, u16) = (120, 40);

/// How often a PTY's output and exit are looked at.
const PUMP_TURN: Duration = Duration::from_millis(15);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A started host for a command, or why there is none.
type Opener = fn(&CreateTerminalRequest, &Path) -> io::Result<Box<dyn PtyHost + Send>>;

/// The command on a local PTY, started at [`PTY_SIZE`].
fn open_local(request: &CreateTerminalRequest, cwd: &Path) -> io::Result<Box<dyn PtyHost + Send>> {
    let mut command = rich_embed::Command::new(&request.command)
        .args(&request.args)
        .cwd(cwd);
    for var in &request.env {
        command = command.env(&var.name, &var.value);
    }
    let mut host = LocalPty::new(command);
    host.start(PTY_SIZE.0, PTY_SIZE.1)?;
    Ok(Box::new(host))
}

/// The agent's terminals: pipes, or PTYs falling back to pipes.
///
/// Their ids carry the runtime that made them (`r2-term_1`): a restarted
/// agent's counters start again, and a retained conversation must not
/// take a new command's output for an old one's.
pub(crate) struct AgentTerminals {
    runtime: u64,
    workspace: Workspace,
    pipes: Terminals,
    pty: bool,
    opener: Opener,
    next: AtomicU64,
    ptys: Mutex<HashMap<TerminalId, Arc<PtyTerminal>>>,
    /// PTY slots taken by commands still starting; changed only under
    /// `ptys`' lock, so a slot is counted from the check on.
    starting: AtomicUsize,
}

impl AgentTerminals {
    /// Terminals inside `workspace`, on PTYs when `pty` is on, for the
    /// agent's runtime 0 ([`AgentTerminals::runtime`] sets another).
    pub fn new(workspace: Workspace, pty: bool) -> AgentTerminals {
        AgentTerminals::with_opener(workspace, pty, open_local)
    }

    /// For the agent's runtime `runtime`: its terminals' ids say so, and
    /// another runtime's are not found.
    #[must_use]
    pub fn runtime(mut self, runtime: u64) -> AgentTerminals {
        self.runtime = runtime;
        self
    }

    fn with_opener(workspace: Workspace, pty: bool, opener: Opener) -> AgentTerminals {
        // Commands on pipes have no controlling terminal: a password prompt
        // fails instead of drawing over the app and reading the next keys.
        AgentTerminals::with_options(
            workspace,
            pty,
            opener,
            TerminalOptions::default().detach(true),
        )
    }

    fn with_options(
        workspace: Workspace,
        pty: bool,
        opener: Opener,
        options: TerminalOptions,
    ) -> AgentTerminals {
        AgentTerminals {
            runtime: 0,
            pipes: Terminals::new(workspace.clone(), options),
            workspace,
            pty,
            opener,
            next: AtomicU64::new(1),
            ptys: Mutex::new(HashMap::new()),
            starting: AtomicUsize::new(0),
        }
    }

    /// `terminal/create`: starts the command, on a PTY when the setting is
    /// on and one opens, else on pipes. Its `cwd` must be inside the
    /// workspace.
    pub fn create(
        &self,
        request: &CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, RpcError> {
        if !self.pty {
            return self.pipes.create(request).map(|r| self.outward(r));
        }
        let cwd = match &request.cwd {
            Some(cwd) => self.workspace.check(cwd)?,
            None => self.workspace.cwd().to_path_buf(),
        };
        let options = self.pipes.options();
        {
            // The slot is taken under the table's lock, before the command
            // starts, so creates racing each other cannot pass the check
            // together.
            let ptys = lock(&self.ptys);
            if ptys.len() + self.starting.load(Ordering::SeqCst) >= options.max_terminals {
                return Err(RpcError::internal(format!(
                    "too many terminals (at most {}): release one first",
                    options.max_terminals
                )));
            }
            self.starting.fetch_add(1, Ordering::SeqCst);
        }
        let started = self.start_pty(request, &cwd);
        let mut ptys = lock(&self.ptys);
        self.starting.fetch_sub(1, Ordering::SeqCst);
        match started {
            Ok(Some(terminal)) => {
                let id = TerminalId(format!("pty_{}", self.next.fetch_add(1, Ordering::SeqCst)));
                ptys.insert(id.clone(), terminal);
                Ok(self.outward(CreateTerminalResponse::new(id)))
            }
            // No PTY here (none left, or none on this system): pipes.
            Ok(None) => {
                drop(ptys);
                self.pipes.create(request).map(|r| self.outward(r))
            }
            Err(e) => Err(e),
        }
    }

    /// Starts `request`'s command on a PTY with its pump thread; `None`
    /// when no PTY opens.
    fn start_pty(
        &self,
        request: &CreateTerminalRequest,
        cwd: &Path,
    ) -> Result<Option<Arc<PtyTerminal>>, RpcError> {
        let options = self.pipes.options();
        let Ok(host) = (self.opener)(request, cwd) else {
            return Ok(None);
        };
        // The agent's limit, below the same ceiling as on pipes.
        let limit = options.output_limit(request);
        let terminal = Arc::new(PtyTerminal {
            host: Mutex::new(host),
            state: Mutex::new(PtyState {
                plain: Plain::new(limit),
                exit: None,
            }),
            changed: Condvar::new(),
        });
        let pumped = Arc::clone(&terminal);
        if let Err(e) = thread::Builder::new()
            .name("cornacai-pty".into())
            .spawn(move || pump(&pumped))
        {
            let _ = lock(&terminal.host).kill();
            return Err(RpcError::internal(format!("cannot watch the command: {e}")));
        }
        Ok(Some(terminal))
    }

    /// A terminal made here, with its id as the agent sees it.
    fn outward(&self, mut made: CreateTerminalResponse) -> CreateTerminalResponse {
        made.terminal_id = TerminalId(format!("r{}-{}", self.runtime, made.terminal_id.0));
        made
    }

    /// `request` with the id this runtime made it under; an id from
    /// another runtime, or none of ours, is not found.
    fn inward(&self, request: &TerminalRequest) -> Result<TerminalRequest, RpcError> {
        let prefix = format!("r{}-", self.runtime);
        match request.terminal_id.0.strip_prefix(&prefix) {
            Some(inner) => Ok(TerminalRequest::new(
                request.session_id.clone(),
                TerminalId(inner.to_owned()),
            )),
            None => Err(RpcError::not_found(format!(
                "no terminal {}",
                request.terminal_id
            ))),
        }
    }

    fn pty(&self, id: &TerminalId) -> Option<Arc<PtyTerminal>> {
        lock(&self.ptys).get(id).cloned()
    }

    /// `terminal/output`.
    pub fn output(&self, request: &TerminalRequest) -> Result<TerminalOutputResponse, RpcError> {
        let request = &self.inward(request)?;
        let Some(terminal) = self.pty(&request.terminal_id) else {
            return self.pipes.output(request);
        };
        let state = lock(&terminal.state);
        let output = TerminalOutputResponse::new(state.plain.text.clone(), state.plain.truncated);
        Ok(match &state.exit {
            Some(exit) => output.exit_status(exit.clone()),
            None => output,
        })
    }

    /// `terminal/wait_for_exit`: until the command exits, or the agent
    /// withdraws the request (`cx`), answered "cancelled".
    pub fn wait_for_exit(
        &self,
        request: &TerminalRequest,
        cx: &RequestContext,
    ) -> Result<TerminalExitStatus, RpcError> {
        let request = &self.inward(request)?;
        let Some(terminal) = self.pty(&request.terminal_id) else {
            return self.pipes.wait_for_exit(request, cx);
        };
        let mut state = lock(&terminal.state);
        loop {
            if let Some(exit) = &state.exit {
                return Ok(exit.clone());
            }
            if cx.is_cancelled() {
                return Err(RpcError::cancelled());
            }
            state = terminal
                .changed
                .wait_timeout(state, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// `terminal/kill`: ends the command; the terminal stays readable.
    pub fn kill(&self, request: &TerminalRequest) -> Result<KillTerminalResponse, RpcError> {
        let request = &self.inward(request)?;
        let Some(terminal) = self.pty(&request.terminal_id) else {
            return self.pipes.kill(request);
        };
        let _ = lock(&terminal.host).kill();
        Ok(KillTerminalResponse::default())
    }

    /// `terminal/release`: ends the command if it still runs and forgets
    /// the terminal.
    pub fn release(&self, request: &TerminalRequest) -> Result<ReleaseTerminalResponse, RpcError> {
        let request = &self.inward(request)?;
        let Some(terminal) = lock(&self.ptys).remove(&request.terminal_id) else {
            return self.pipes.release(request);
        };
        let _ = lock(&terminal.host).kill();
        Ok(ReleaseTerminalResponse::default())
    }

    /// Ends every command still running, on pipes or a PTY: the agent
    /// that asked for them has gone, and no one is left to release them.
    pub fn kill_all(&self) {
        for terminal in lock(&self.ptys).values() {
            let _ = lock(&terminal.host).kill();
        }
        self.pipes.kill_all();
    }
}

impl Drop for AgentTerminals {
    fn drop(&mut self) {
        self.kill_all();
    }
}

struct PtyState {
    plain: Plain,
    exit: Option<TerminalExitStatus>,
}

struct PtyTerminal {
    host: Mutex<Box<dyn PtyHost + Send>>,
    state: Mutex<PtyState>,
    changed: Condvar,
}

/// Reads the command's output as it comes, until it has exited.
fn pump(terminal: &PtyTerminal) {
    loop {
        let (bytes, exit) = {
            let mut host = lock(&terminal.host);
            let bytes = host.read();
            // Reported only once the output before it has been read.
            let exit = host.exit_status();
            (bytes, exit)
        };
        if !bytes.is_empty() || exit.is_some() {
            let mut state = lock(&terminal.state);
            state.plain.push(&bytes);
            if let Some(status) = &exit {
                state.exit = Some(match status.signal() {
                    Some(signal) => TerminalExitStatus::default().signal(signal),
                    None => TerminalExitStatus::default().exit_code(status.code()),
                });
            }
            terminal.changed.notify_all();
        }
        if exit.is_some() {
            return;
        }
        thread::sleep(PUMP_TURN);
    }
}

/// Where [`Plain`] is in an escape sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Escape {
    None,
    /// After `ESC`.
    Start,
    /// After `ESC` and an intermediate byte.
    Intermediate,
    /// A control sequence, after `ESC [`.
    Csi,
    /// A string (OSC, DCS, APC, PM, SOS), to BEL or `ESC \`.
    InString,
    /// `ESC` inside a string.
    StringEnd,
}

/// A terminal's output read as plain text, kept to a byte limit.
#[derive(Clone, Debug)]
pub(crate) struct Plain {
    text: String,
    truncated: bool,
    limit: usize,
    /// Where the current line starts in `text`.
    line_start: usize,
    /// A carriage return seen: the next character starts the line again.
    returned: bool,
    escape: Escape,
    /// Bytes of a character not yet whole.
    partial: Vec<u8>,
}

impl Plain {
    /// Empty, keeping at most `limit` bytes (the oldest dropped, on a
    /// character boundary).
    pub fn new(limit: usize) -> Plain {
        Plain {
            text: String::new(),
            truncated: false,
            limit,
            line_start: 0,
            returned: false,
            escape: Escape::None,
            partial: Vec::new(),
        }
    }

    /// The text so far.
    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether older text was dropped for the limit.
    #[cfg(test)]
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The text read so far.
    pub(crate) fn into_text(self) -> String {
        self.text
    }

    /// Reads `bytes`, as they came from the terminal.
    pub fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.byte(byte);
        }
        if self.text.len() > self.limit {
            let mut cut = self.text.len() - self.limit;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            self.text.drain(..cut);
            self.line_start = self.line_start.saturating_sub(cut);
            self.truncated = true;
        }
    }

    fn byte(&mut self, byte: u8) {
        match self.escape {
            Escape::None => {}
            Escape::Start => {
                self.escape = match byte {
                    b'[' => Escape::Csi,
                    b']' | b'P' | b'_' | b'^' | b'X' => Escape::InString,
                    0x20..=0x2f => Escape::Intermediate,
                    _ => Escape::None,
                };
                return;
            }
            Escape::Intermediate => {
                if !(0x20..=0x2f).contains(&byte) {
                    self.escape = Escape::None;
                }
                return;
            }
            Escape::Csi => {
                if (0x40..=0x7e).contains(&byte) {
                    self.escape = Escape::None;
                }
                return;
            }
            Escape::InString => {
                match byte {
                    0x07 => self.escape = Escape::None,
                    0x1b => self.escape = Escape::StringEnd,
                    _ => {}
                }
                return;
            }
            Escape::StringEnd => {
                self.escape = if byte == b'\\' {
                    Escape::None
                } else {
                    Escape::InString
                };
                return;
            }
        }
        match byte {
            0x1b => {
                self.partial.clear();
                self.escape = Escape::Start;
            }
            b'\r' => self.returned = true,
            b'\n' => {
                self.returned = false;
                self.text.push('\n');
                self.line_start = self.text.len();
            }
            0x08 => {
                if self.text.len() > self.line_start {
                    self.text.pop();
                }
            }
            b'\t' => self.char('\t'),
            0x00..=0x1f | 0x7f => {}
            0x20..=0x7e => self.char(byte as char),
            _ => {
                self.partial.push(byte);
                match std::str::from_utf8(&self.partial) {
                    Ok(text) => {
                        let text = text.to_owned();
                        self.partial.clear();
                        for c in text.chars() {
                            self.char(c);
                        }
                    }
                    Err(e) if e.error_len().is_some() => {
                        self.partial.clear();
                        self.char(char::REPLACEMENT_CHARACTER);
                    }
                    Err(_) => {}
                }
            }
        }
    }

    fn char(&mut self, c: char) {
        if self.returned {
            self.returned = false;
            self.text.truncate(self.line_start);
        }
        self.text.push(c);
    }
}

#[cfg(test)]
mod tests {

    /// A command on pipes cannot reach the terminal: it leads a session of
    /// its own, with none.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_command_on_pipes_leads_a_session_with_no_terminal() {
        use rich_acp::{CreateTerminalRequest, RequestContext, TerminalRequest};
        let terminals = AgentTerminals::new(Workspace::new(std::env::temp_dir()).unwrap(), false);
        let made = terminals
            .create(&CreateTerminalRequest::new("s", "sh").args([
                "-c",
                "cut -d' ' -f6 /proc/$$/stat; echo $$; (: < /dev/tty) 2>/dev/null || echo none",
            ]))
            .unwrap();
        let request = TerminalRequest::new("s", made.terminal_id);
        terminals
            .wait_for_exit(&request, &RequestContext::new(1, "terminal/wait_for_exit"))
            .unwrap();
        let out = terminals.output(&request).unwrap().output;
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], lines[1], "{out}");
        assert_eq!(lines[2], "none", "{out}");
        terminals.release(&request).unwrap();
    }

    use super::*;

    fn plain(bytes: &[u8]) -> String {
        let mut plain = Plain::new(usize::MAX);
        plain.push(bytes);
        plain.text().to_owned()
    }

    #[test]
    fn terminal_output_reads_as_the_terminal_shows_it() {
        // Colour and a title gone; CRLF a newline.
        assert_eq!(
            plain(b"\x1b]0;title\x07\x1b[1;32mok\x1b[0m\r\nnext\r\n"),
            "ok\nnext\n"
        );
        // A progress bar keeps its last state.
        assert_eq!(plain(b"10%\r50%\r100%\ndone"), "100%\ndone");
        // A backspace takes back a character, never past the line.
        assert_eq!(plain(b"ab\x08c\n\x08x"), "ac\nx");
        // UTF-8 split anywhere, and a bad byte replaced.
        let mut split = Plain::new(usize::MAX);
        split.push(&"é€".as_bytes()[..3]);
        split.push(&"é€".as_bytes()[3..]);
        assert_eq!(split.text(), "é€");
        assert_eq!(plain(b"a\xffb"), "a\u{fffd}b");
        // A string ended by ESC \, and a two-byte escape.
        assert_eq!(plain(b"\x1bP1;2\x1b\\x\x1b=y\x1b(Bz"), "xyz");
    }

    #[test]
    fn the_limit_drops_the_oldest_on_a_character_boundary() {
        let mut plain = Plain::new(4);
        plain.push("aé€".as_bytes());
        assert!(plain.truncated());
        assert_eq!(plain.text(), "€");
        // A carriage return after the cut starts the kept line again.
        let mut plain = Plain::new(6);
        plain.push(b"0123456789\rab");
        assert_eq!(plain.text(), "ab");
    }

    fn workspace(name: &str) -> Workspace {
        let dir =
            std::env::temp_dir().join(format!("cornacai-terms-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Workspace::new(dir.canonicalize().unwrap()).unwrap()
    }

    fn echo(text: &str) -> CreateTerminalRequest {
        CreateTerminalRequest::new("s", "echo").args([text])
    }

    fn run(terminals: &AgentTerminals, request: &CreateTerminalRequest) -> (TerminalId, String) {
        let id = terminals.create(request).unwrap().terminal_id;
        let asked = TerminalRequest::new("s", id.clone());
        let exit = terminals
            .wait_for_exit(&asked, &RequestContext::new(1, "terminal/wait_for_exit"))
            .unwrap();
        assert_eq!(exit.exit_code, Some(0));
        let out = terminals.output(&asked).unwrap();
        terminals.release(&asked).unwrap();
        (id, out.output)
    }

    #[cfg(unix)]
    #[test]
    fn a_command_runs_on_a_pty_when_asked() {
        let terminals = AgentTerminals::new(workspace("pty"), true).runtime(1);
        let mut request = echo("x");
        request.command = "sh".into();
        request.args = vec![
            "-c".into(),
            "[ -t 1 ] && printf 'on a tty\\033[31m!\\033[0m\\n' || echo 'on pipes'".into(),
        ];
        let (id, out) = run(&terminals, &request);
        assert!(id.0.starts_with("r1-pty_"), "{id}");
        assert_eq!(out.trim_end(), "on a tty!");
    }

    #[test]
    fn without_the_setting_or_a_pty_commands_run_on_pipes() {
        let terminals = AgentTerminals::new(workspace("pipes"), false).runtime(1);
        let (id, out) = run(&terminals, &echo("piped"));
        assert!(id.0.starts_with("r1-term_"), "{id}");
        assert_eq!(out.trim_end(), "piped");
        fn no_pty(_: &CreateTerminalRequest, _: &Path) -> io::Result<Box<dyn PtyHost + Send>> {
            Err(io::Error::other("no PTY here"))
        }
        let terminals = AgentTerminals::with_opener(workspace("fallback"), true, no_pty).runtime(1);
        let (id, out) = run(&terminals, &echo("fell back"));
        assert!(id.0.starts_with("r1-term_"), "{id}");
        assert_eq!(out.trim_end(), "fell back");
    }

    /// PTY creates racing each other make no more terminals than the
    /// limit: a slot is taken before the command starts.
    #[cfg(unix)]
    #[test]
    fn concurrent_pty_creates_respect_the_limit() {
        let terminals = Arc::new(AgentTerminals::with_options(
            workspace("pty-race"),
            true,
            open_local,
            TerminalOptions::default().max_terminals(1),
        ));
        let start = Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (terminals, start) = (Arc::clone(&terminals), Arc::clone(&start));
                thread::spawn(move || {
                    start.wait();
                    terminals.create(&CreateTerminalRequest::new("s", "sleep").args(["5"]))
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let made: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        // Every one opens a PTY here, as in `a_command_runs_on_a_pty_when_asked`.
        assert_eq!(made.len(), 1, "{results:?}");
        for refused in results.iter().filter_map(|r| r.as_ref().err()) {
            assert!(refused.message.contains("too many terminals"), "{refused}");
        }
        terminals.kill_all();
    }

    #[test]
    fn a_pty_terminal_stays_inside_the_workspace() {
        let terminals = AgentTerminals::new(workspace("outside"), true);
        let mut request = echo("x");
        request.cwd = Some(std::env::temp_dir().canonicalize().unwrap());
        assert!(terminals.create(&request).is_err());
    }

    #[test]
    fn a_restarted_runtime_never_reuses_an_id() {
        let first = AgentTerminals::new(workspace("first"), false).runtime(1);
        let second = AgentTerminals::new(workspace("second"), false).runtime(2);
        let old = first.create(&echo("old")).unwrap().terminal_id;
        let new = second.create(&echo("new")).unwrap().terminal_id;
        assert_ne!(old, new);
        // The old runtime's id names nothing in the new one.
        let stale = TerminalRequest::new("s", old);
        assert!(second.output(&stale).is_err());
        let (_, out) = run(&second, &echo("again"));
        assert_eq!(out.trim_end(), "again");
    }
}
