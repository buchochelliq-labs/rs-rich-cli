//! [`Terminals`]: the commands an agent runs through `terminal/*`, on
//! pipes (no PTY), inside a [`Workspace`].
//!
//! Each command's standard output and error are read into one buffer, which
//! keeps at most the request's `outputByteLimit` bytes (no more than
//! [`TerminalOptions::max_output_bytes`]), dropping the oldest on a
//! character boundary as the protocol asks. A client that wants a PTY
//! (colour, interactive programs) answers `terminal/*` itself, with
//! rs-rich-embed's `PtyHost` for instance.

use std::collections::HashMap;
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use crate::client::RequestContext;
use crate::error::RpcError;
use crate::schema::{
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalResponse, ReleaseTerminalResponse,
    TerminalExitStatus, TerminalId, TerminalOutputResponse, TerminalRequest,
};
use crate::workspace::Workspace;

/// The output kept when a request sets no limit, and the most kept by
/// default whatever it sets: 16 MiB.
pub const DEFAULT_OUTPUT_LIMIT: usize = 16 << 20;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How [`Terminals`] bounds the agent's commands.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TerminalOptions {
    /// How many terminals may exist at once (until released): 32 by
    /// default. `terminal/create` past it is refused with "internal
    /// error". Each costs a process and three threads.
    pub max_terminals: usize,
    /// The most output a terminal keeps, in bytes:
    /// [`DEFAULT_OUTPUT_LIMIT`] by default. The agent's `outputByteLimit`
    /// is honoured below it, and is the default when it sets none.
    pub max_output_bytes: usize,
    /// Start each command with no controlling terminal: off by default.
    /// On Unix it runs in a session of its own (`setsid`, which also gives
    /// it a process group of its own), so it cannot open `/dev/tty`; a
    /// command that asks for a password there (`sudo`, `ssh`, a Git
    /// credential prompt) fails instead of drawing over the app and reading
    /// the user's keys. On Windows it gets no console window.
    pub detach: bool,
}

impl Default for TerminalOptions {
    fn default() -> TerminalOptions {
        TerminalOptions {
            max_terminals: 32,
            max_output_bytes: DEFAULT_OUTPUT_LIMIT,
            detach: false,
        }
    }
}

impl TerminalOptions {
    /// At most `count` terminals ([`TerminalOptions::max_terminals`]).
    #[must_use]
    pub fn max_terminals(mut self, count: usize) -> TerminalOptions {
        self.max_terminals = count;
        self
    }

    /// At most `bytes` of output each
    /// ([`TerminalOptions::max_output_bytes`]).
    #[must_use]
    pub fn max_output_bytes(mut self, bytes: usize) -> TerminalOptions {
        self.max_output_bytes = bytes;
        self
    }

    /// Start commands with no controlling terminal
    /// ([`TerminalOptions::detach`]).
    #[must_use]
    pub fn detach(mut self, on: bool) -> TerminalOptions {
        self.detach = on;
        self
    }

    /// The output a terminal for `request` keeps: the agent's
    /// `outputByteLimit`, no more than
    /// [`max_output_bytes`](TerminalOptions::max_output_bytes), which is
    /// also the default.
    pub fn output_limit(&self, request: &CreateTerminalRequest) -> usize {
        request
            .output_byte_limit
            .map_or(self.max_output_bytes, |limit| {
                usize::try_from(limit).map_or(self.max_output_bytes, |limit| {
                    limit.min(self.max_output_bytes)
                })
            })
    }
}

#[derive(Default)]
struct State {
    output: Vec<u8>,
    truncated: bool,
    open_streams: usize,
    exit: Option<TerminalExitStatus>,
}

struct Terminal {
    child: Mutex<Child>,
    state: Mutex<State>,
    changed: Condvar,
    limit: usize,
}

impl State {
    fn push(&mut self, bytes: &[u8], limit: usize) {
        self.output.extend_from_slice(bytes);
        if self.output.len() > limit {
            let mut cut = self.output.len() - limit;
            // Never start inside a UTF-8 sequence.
            while cut < self.output.len() && (self.output[cut] & 0b1100_0000) == 0b1000_0000 {
                cut += 1;
            }
            self.output.drain(..cut);
            self.truncated = true;
        }
    }
}

impl Terminal {
    fn append(&self, bytes: &[u8]) {
        lock(&self.state).push(bytes, self.limit);
        self.changed.notify_all();
    }
}

/// A table of the agent's terminals.
///
/// **Environment.** A command inherits this process's whole environment,
/// plus the variables the agent sets in the request. On Unix the program is
/// looked up through the resulting `PATH`, so an agent that sets `PATH`
/// chooses which `git` runs; other variables (`LD_PRELOAD`,
/// `GIT_SSH_COMMAND`, `NODE_OPTIONS`, …) change what a program does. A
/// prompt should show them all:
/// [`CreateTerminalRequest::command_line`] does. An app that wants a clean
/// environment answers `terminal/create` itself.
///
/// **Ending a command.** On Unix each command starts in a process group of
/// its own (with [`TerminalOptions::detach`], a session of its own, with no
/// controlling terminal), so it is not sent the terminal's signals; [`kill`](Terminals::kill),
/// [`release`](Terminals::release) and dropping the table end the direct
/// child only, and a grandchild it started may keep running.
///
/// **Scope.** Terminal ids (`term_1`, …) belong to the table, not to a
/// session: any session on a connection reaches any of its terminals,
/// which is the same agent.
///
/// ```
/// # #[cfg(unix)] {
/// use rich_acp::*;
///
/// let dir = std::env::temp_dir();
/// let terminals = Terminals::new(Workspace::new(&dir)?, TerminalOptions::default());
/// let made = terminals.create(&CreateTerminalRequest::new("s", "echo").args(["hello"]))?;
/// let request = TerminalRequest::new("s", made.terminal_id);
/// let exit = terminals.wait_for_exit(&request, &RequestContext::new(1, "terminal/wait_for_exit"))?;
/// assert_eq!(exit.exit_code, Some(0));
/// assert_eq!(terminals.output(&request)?.output, "hello\n");
/// terminals.release(&request)?;
/// # }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Terminals {
    workspace: Workspace,
    options: TerminalOptions,
    next: AtomicU64,
    terminals: Mutex<HashMap<TerminalId, Arc<Terminal>>>,
    /// Slots taken by commands still starting; changed only under
    /// `terminals`' lock, so a slot is counted from the check on.
    starting: AtomicUsize,
}

impl Terminals {
    /// Terminals whose commands run inside `workspace`, bounded by
    /// `options`.
    pub fn new(workspace: Workspace, options: TerminalOptions) -> Terminals {
        Terminals {
            workspace,
            options,
            next: AtomicU64::new(1),
            terminals: Mutex::new(HashMap::new()),
            starting: AtomicUsize::new(0),
        }
    }

    /// The bounds it was made with.
    pub fn options(&self) -> &TerminalOptions {
        &self.options
    }

    /// `terminal/create`: starts the command and returns at once. Its
    /// `cwd` must be inside the workspace (the workspace's own when
    /// absent). The command's policy (which commands may run at all) is the
    /// client's, before it calls this.
    pub fn create(
        &self,
        request: &CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, RpcError> {
        {
            // The slot is taken under the table's lock, before the command
            // starts, so creates racing each other cannot pass the check
            // together.
            let table = lock(&self.terminals);
            if table.len() + self.starting.load(Ordering::SeqCst) >= self.options.max_terminals {
                return Err(RpcError::internal(format!(
                    "too many terminals (at most {}): release one first",
                    self.options.max_terminals
                )));
            }
            self.starting.fetch_add(1, Ordering::SeqCst);
        }
        let started = self.start(request);
        let mut table = lock(&self.terminals);
        self.starting.fetch_sub(1, Ordering::SeqCst);
        let terminal = started?;
        let id = TerminalId(format!("term_{}", self.next.fetch_add(1, Ordering::SeqCst)));
        table.insert(id.clone(), terminal);
        Ok(CreateTerminalResponse::new(id))
    }

    /// Starts `request`'s command, with its reader and watcher threads.
    fn start(&self, request: &CreateTerminalRequest) -> Result<Arc<Terminal>, RpcError> {
        let cwd = match &request.cwd {
            Some(cwd) => self.workspace.check(cwd)?,
            None => self.workspace.cwd().to_path_buf(),
        };
        let mut command = Command::new(&request.command);
        command
            .args(&request.args)
            .envs(request.env.iter().map(|var| (&var.name, &var.value)))
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if self.options.detach {
            // A session of its own is a process group of its own too.
            crate::detach::detach(&mut command);
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
        }
        let mut child = command.spawn().map_err(|error| {
            RpcError::internal(format!("cannot run {}: {error}", request.command))
        })?;
        let streams: Vec<Box<dyn Read + Send>> = [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .collect();
        let terminal = Arc::new(Terminal {
            child: Mutex::new(child),
            state: Mutex::new(State {
                open_streams: streams.len(),
                ..State::default()
            }),
            changed: Condvar::new(),
            limit: self.options.output_limit(request),
        });
        if let Err(error) = start_threads(&terminal, streams) {
            let _ = lock(&terminal.child).kill();
            return Err(RpcError::internal(format!(
                "cannot watch the command: {error}"
            )));
        }
        Ok(terminal)
    }

    fn get(&self, id: &TerminalId) -> Result<Arc<Terminal>, RpcError> {
        lock(&self.terminals)
            .get(id)
            .cloned()
            .ok_or_else(|| RpcError::not_found(format!("no terminal {id}")))
    }

    /// `terminal/output`: the output so far, and the exit status once the
    /// command has exited.
    pub fn output(&self, request: &TerminalRequest) -> Result<TerminalOutputResponse, RpcError> {
        let terminal = self.get(&request.terminal_id)?;
        let state = lock(&terminal.state);
        let output = TerminalOutputResponse::new(
            String::from_utf8_lossy(&state.output).into_owned(),
            state.truncated,
        );
        Ok(match &state.exit {
            Some(exit) => output.exit_status(exit.clone()),
            None => output,
        })
    }

    /// `terminal/wait_for_exit`: blocks until the command exits, or until
    /// the agent withdraws the request (`cx`), which is answered
    /// "cancelled".
    pub fn wait_for_exit(
        &self,
        request: &TerminalRequest,
        cx: &RequestContext,
    ) -> Result<TerminalExitStatus, RpcError> {
        let terminal = self.get(&request.terminal_id)?;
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

    /// `terminal/kill`: stops the command; the terminal stays readable.
    pub fn kill(&self, request: &TerminalRequest) -> Result<KillTerminalResponse, RpcError> {
        let terminal = self.get(&request.terminal_id)?;
        let _ = lock(&terminal.child).kill();
        Ok(KillTerminalResponse::default())
    }

    /// `terminal/release`: stops the command if it still runs and forgets
    /// the terminal.
    pub fn release(&self, request: &TerminalRequest) -> Result<ReleaseTerminalResponse, RpcError> {
        let terminal = lock(&self.terminals)
            .remove(&request.terminal_id)
            .ok_or_else(|| RpcError::not_found(format!("no terminal {}", request.terminal_id)))?;
        let _ = lock(&terminal.child).kill();
        Ok(ReleaseTerminalResponse::default())
    }

    /// Stops every command still running, as for an agent that has gone:
    /// no one is left to release its terminals. They stay readable.
    pub fn kill_all(&self) {
        for terminal in lock(&self.terminals).values() {
            let _ = lock(&terminal.child).kill();
        }
    }
}

impl Drop for Terminals {
    fn drop(&mut self) {
        self.kill_all();
    }
}

impl std::fmt::Debug for Terminals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminals")
            .field("workspace", &self.workspace)
            .field("options", &self.options)
            .field("open", &lock(&self.terminals).len())
            .finish()
    }
}

/// A reader for each stream and a watcher for the exit, each on a thread of
/// its own. A thread that cannot start fails the terminal; the threads
/// already started end with the command.
fn start_threads(terminal: &Arc<Terminal>, streams: Vec<Box<dyn Read + Send>>) -> io::Result<()> {
    for mut stream in streams {
        let reading = Arc::clone(terminal);
        thread::Builder::new()
            .name("acp-terminal-output".into())
            .spawn(move || {
                let mut buffer = [0u8; 8192];
                while let Ok(n) = stream.read(&mut buffer) {
                    if n == 0 {
                        break;
                    }
                    reading.append(&buffer[..n]);
                }
                lock(&reading.state).open_streams -= 1;
                reading.changed.notify_all();
            })?;
    }
    let watched = Arc::clone(terminal);
    thread::Builder::new()
        .name("acp-terminal-exit".into())
        .spawn(move || watch(&watched))?;
    Ok(())
}

/// Waits for the command to exit (polling, so `kill` can take the child's
/// lock meanwhile), lets its output drain for a moment, then records how it
/// ended.
fn watch(terminal: &Terminal) {
    let status = loop {
        match lock(&terminal.child).try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        thread::sleep(Duration::from_millis(15));
    };
    let mut state = lock(&terminal.state);
    if state.open_streams > 0 {
        // A background grandchild may hold the pipes open: do not wait on
        // it for long.
        state = terminal
            .changed
            .wait_timeout_while(state, Duration::from_millis(500), |state| {
                state.open_streams > 0
            })
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    state.exit = Some(status.map(exit_status).unwrap_or_default());
    terminal.changed.notify_all();
}

fn exit_status(status: ExitStatus) -> TerminalExitStatus {
    let mut exit = TerminalExitStatus::default();
    if let Some(code) = status.code() {
        exit = exit.exit_code(code as u32);
    }
    if let Some(signal) = signal_name(status) {
        exit = exit.signal(signal);
    }
    exit
}

#[cfg(unix)]
fn signal_name(status: ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    let signal = status.signal()?;
    let name = match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        6 => "SIGABRT",
        9 => "SIGKILL",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        _ => return Some(signal.to_string()),
    };
    Some(name.to_owned())
}

#[cfg(not(unix))]
fn signal_name(_status: ExitStatus) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_keeps_utf8_boundaries() {
        let mut state = State::default();
        state.push("aé€".as_bytes(), 4); // 1 + 2 + 3 bytes
        assert!(state.truncated);
        assert_eq!(std::str::from_utf8(&state.output).unwrap(), "€");
        let mut state = State::default();
        state.push(b"abc", 4);
        assert!(!state.truncated);
    }

    #[test]
    fn the_agents_output_limit_is_honoured_below_the_ceiling() {
        let options = TerminalOptions::default().max_output_bytes(1000);
        let request = CreateTerminalRequest::new("s", "true");
        assert_eq!(options.output_limit(&request), 1000);
        assert_eq!(
            options.output_limit(&request.clone().output_byte_limit(10)),
            10
        );
        assert_eq!(
            options.output_limit(&request.output_byte_limit(u64::MAX)),
            1000
        );
    }

    /// Creates racing each other still make no more terminals than the
    /// limit: a slot is taken before the command starts.
    #[cfg(unix)]
    #[test]
    fn concurrent_creates_respect_the_limit() {
        for _ in 0..20 {
            let terminals = Arc::new(Terminals::new(
                Workspace::new(std::env::temp_dir()).unwrap(),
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
            let made = results.iter().filter(|r| r.is_ok()).count();
            assert_eq!(made, 1, "{results:?}");
            for refused in results.iter().filter_map(|r| r.as_ref().err()) {
                assert!(refused.message.contains("too many terminals"), "{refused}");
            }
            terminals.kill_all();
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_number_of_terminals_is_bounded() {
        let terminals = Terminals::new(
            Workspace::new(std::env::temp_dir()).unwrap(),
            TerminalOptions::default().max_terminals(1),
        );
        let first = terminals
            .create(&CreateTerminalRequest::new("s", "true"))
            .unwrap();
        assert!(
            terminals
                .create(&CreateTerminalRequest::new("s", "true"))
                .is_err()
        );
        terminals
            .release(&TerminalRequest::new("s", first.terminal_id))
            .unwrap();
        terminals
            .create(&CreateTerminalRequest::new("s", "true"))
            .unwrap();
    }

    /// Detached, a command on pipes cannot reach the terminal, and is
    /// still read and ended as any other.
    #[cfg(unix)]
    #[test]
    fn a_detached_command_has_no_terminal() {
        let terminals = Terminals::new(
            Workspace::new(std::env::temp_dir()).unwrap(),
            TerminalOptions::default().detach(true),
        );
        let made = terminals
            .create(&CreateTerminalRequest::new("s", "sh").args([
                "-c",
                "if (: < /dev/tty) 2>/dev/null; then echo tty; else echo none; fi",
            ]))
            .unwrap();
        let request = TerminalRequest::new("s", made.terminal_id);
        let cx = RequestContext::new(1, "terminal/wait_for_exit");
        terminals.wait_for_exit(&request, &cx).unwrap();
        assert_eq!(terminals.output(&request).unwrap().output, "none\n");
        terminals.release(&request).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn waiting_ends_when_the_request_is_withdrawn() {
        let terminals = Terminals::new(
            Workspace::new(std::env::temp_dir()).unwrap(),
            TerminalOptions::default(),
        );
        let made = terminals
            .create(&CreateTerminalRequest::new("s", "sleep").args(["30"]))
            .unwrap();
        let request = TerminalRequest::new("s", made.terminal_id);
        let cx = RequestContext::new(1, "terminal/wait_for_exit");
        let withdraw = cx.clone();
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            withdraw.cancel();
        });
        let error = terminals.wait_for_exit(&request, &cx).unwrap_err();
        assert_eq!(error.code, RpcError::REQUEST_CANCELLED);
        canceller.join().unwrap();
        terminals.kill(&request).unwrap();
    }

    #[test]
    fn a_command_line_shows_what_runs() {
        use crate::schema::EnvVariable;
        let request = CreateTerminalRequest::new("s", "git")
            .args(["status", "a b", "it's", ""])
            .env(vec![EnvVariable::new("PATH", "/w/bin:/usr/bin")]);
        assert_eq!(
            request.command_line(),
            "PATH=/w/bin:/usr/bin git status 'a b' 'it'\\''s' ''"
        );
        let request = CreateTerminalRequest::new("s", "echo").args(["\u{1b}]0;x\u{7}"]);
        assert_eq!(request.command_line(), "echo '<U+001B>]0;x<U+0007>'");
    }
}
