//! [`Connection`]: JSON-RPC 2.0 to an agent, one message per line.
//!
//! One reader thread parses what the agent writes and routes it: a response
//! to the [`Pending`] call waiting on it, a `session/update` to
//! [`Client::session_update`] in arrival order, and each request from the
//! agent to a thread of its own, whose answer is written back when the
//! handler returns. Writes from any thread are serialised by a lock; a
//! message is one line because serde_json escapes every newline.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::marker::PhantomData;
use std::panic::{self, AssertUnwindSafe};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::client::{Client, RequestContext};
use crate::error::{Error, ProtocolError, RpcError};
use crate::schema::{
    AgentCapabilities, AuthMethodId, AuthenticateRequest, AuthenticateResponse, AvailableCommand,
    CancelNotification, ClientCapabilities, InitializeRequest, InitializeResponse,
    LoadSessionRequest, LoadSessionResponse, NewSessionRequest, NewSessionResponse, PlanEntry,
    PromptRequest, PromptResponse, RequestPermissionResponse, SUPPORTED_PROTOCOL_VERSIONS,
    SessionId, SessionNotification, SetSessionModeRequest, SetSessionModeResponse, ToolCallContent,
    ToolCallLocation,
};

/// What a waiting call is woken with.
type Reply = Result<Value, Error>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a [`Connection`] bounds what the agent sends and how it ends the
/// agent. The defaults suit a client talking to one agent; every limit
/// answers or reports what goes past it rather than failing the
/// connection.
///
/// ```
/// use std::time::Duration;
/// use rich_acp::ConnectionOptions;
///
/// let options = ConnectionOptions::default()
///     .control_timeout(Some(Duration::from_secs(120)))
///     .max_concurrent_requests(16);
/// assert_eq!(options.max_message_bytes, 64 << 20);
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionOptions {
    /// How long a control call (not a prompt) waits for its answer before
    /// [`Error::Timeout`]; `None` (the default): for ever. See
    /// [`Connection::set_control_timeout`].
    pub control_timeout: Option<Duration>,
    /// The largest message read from the agent, in bytes: 64 MiB by
    /// default, room for an embedded image or a big file. A longer line is
    /// read to its end and dropped, and reported as
    /// [`ProtocolError::Oversized`]; a request whose id can be read is
    /// answered "invalid request", and a call whose answer it was fails
    /// with [`Error::Protocol`].
    pub max_message_bytes: usize,
    /// The longest standard-error line passed to [`Client::agent_log`], in
    /// bytes: 64 KiB by default. A longer line is cut, marked with `…`,
    /// and passed on.
    pub max_log_line_bytes: usize,
    /// How many of the agent's requests may be handled at once: 64 by
    /// default. One past it is answered "internal error" ("too many
    /// requests") without a thread. They are not queued: handlers block on
    /// the user, so a full queue would wait behind them.
    pub max_concurrent_requests: usize,
    /// How long dropping the connection lets a spawned agent exit after its
    /// input is closed, before killing it: 2 s by default. The drop does
    /// not wait: a thread of its own does.
    pub shutdown_grace: Duration,
    /// Start a spawned agent with no controlling terminal: off by default.
    /// On Unix it runs in a session of its own (`setsid`), so neither it
    /// nor what it starts can open `/dev/tty` to draw over the app or read
    /// the user's keys; a password prompt it runs (`sudo`, `ssh`) fails
    /// instead of taking the screen. On Windows it gets no console window.
    /// Only [`Connection::spawn_with`] reads it.
    pub detach: bool,
}

impl Default for ConnectionOptions {
    fn default() -> ConnectionOptions {
        ConnectionOptions {
            control_timeout: None,
            max_message_bytes: 64 << 20,
            max_log_line_bytes: 64 << 10,
            max_concurrent_requests: 64,
            shutdown_grace: Duration::from_secs(2),
            detach: false,
        }
    }
}

impl ConnectionOptions {
    /// Start the agent with no controlling terminal
    /// ([`ConnectionOptions::detach`]).
    #[must_use]
    pub fn detach(mut self, on: bool) -> ConnectionOptions {
        self.detach = on;
        self
    }

    /// Bound the control calls ([`ConnectionOptions::control_timeout`]).
    #[must_use]
    pub fn control_timeout(mut self, timeout: Option<Duration>) -> ConnectionOptions {
        self.control_timeout = timeout;
        self
    }

    /// The largest message read
    /// ([`ConnectionOptions::max_message_bytes`]).
    #[must_use]
    pub fn max_message_bytes(mut self, bytes: usize) -> ConnectionOptions {
        self.max_message_bytes = bytes;
        self
    }

    /// The longest log line passed on
    /// ([`ConnectionOptions::max_log_line_bytes`]).
    #[must_use]
    pub fn max_log_line_bytes(mut self, bytes: usize) -> ConnectionOptions {
        self.max_log_line_bytes = bytes;
        self
    }

    /// How many requests are handled at once
    /// ([`ConnectionOptions::max_concurrent_requests`]).
    #[must_use]
    pub fn max_concurrent_requests(mut self, requests: usize) -> ConnectionOptions {
        self.max_concurrent_requests = requests;
        self
    }

    /// How long a dropped connection's agent may take to exit
    /// ([`ConnectionOptions::shutdown_grace`]).
    #[must_use]
    pub fn shutdown_grace(mut self, grace: Duration) -> ConnectionOptions {
        self.shutdown_grace = grace;
        self
    }
}

/// A request from the agent still being handled.
struct InFlight {
    id: Value,
    cx: RequestContext,
    /// For a permission request: its session, which `cancel` answers.
    permission: Option<SessionId>,
}

/// How many abandoned request ids are remembered, to tell a late answer
/// from one to a request never sent.
const ABANDONED_KEPT: usize = 256;

struct Shared {
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    /// The agent's input is to be closed: by whoever holds the writer, once
    /// it is done, when it is held.
    ending: AtomicBool,
    pending: Mutex<HashMap<u64, Sender<Reply>>>,
    abandoned: Mutex<VecDeque<u64>>,
    next_id: AtomicU64,
    closed: AtomicBool,
    offered: Mutex<ClientCapabilities>,
    agent: Mutex<Option<AgentCapabilities>>,
    in_flight: Mutex<HashMap<String, InFlight>>,
    /// How long a control call (not a prompt) waits for its answer.
    control_timeout: Mutex<Option<Duration>>,
    options: ConnectionOptions,
    client: Arc<dyn Client>,
}

impl Shared {
    fn write(&self, message: &Value) -> Result<(), Error> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        let written = {
            let mut writer = lock(&self.writer);
            match writer.as_mut() {
                Some(writer) if !self.ending.load(Ordering::SeqCst) => {
                    writer.write_all(&line).and_then(|()| writer.flush())
                }
                _ => return Err(Error::Closed),
            }
        };
        if self.ending.load(Ordering::SeqCst) {
            // Asked while this write held the writer.
            self.end_input();
        }
        Ok(written?)
    }

    /// Closes the agent's input, or, while a message is being written to it
    /// (an agent that does not read blocks that for as long as it likes),
    /// has that write close it when it is done. Never waits.
    fn end_input(&self) {
        self.ending.store(true, Ordering::SeqCst);
        match self.writer.try_lock() {
            Ok(mut writer) => drop(writer.take()),
            Err(TryLockError::Poisoned(writer)) => drop(writer.into_inner().take()),
            Err(TryLockError::WouldBlock) => {}
        }
    }

    fn respond(&self, id: Value, reply: Result<Value, RpcError>) {
        let message = match reply {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        // The agent may be gone; there is no one left to tell.
        let _ = self.write(&message);
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // Dropping the senders wakes every waiting call with `Closed`.
        lock(&self.pending).clear();
    }

    /// Stops waiting for request `id`'s answer.
    fn abandon(&self, id: u64) {
        if lock(&self.pending).remove(&id).is_some() {
            let mut abandoned = lock(&self.abandoned);
            if abandoned.len() == ABANDONED_KEPT {
                abandoned.pop_front();
            }
            abandoned.push_back(id);
        }
    }

    /// Tells the client, which may panic: caught, as every callback is.
    fn report(&self, error: ProtocolError) {
        let client = &self.client;
        // A panic in `protocol_error` itself is not reported again.
        let _ = panic::catch_unwind(AssertUnwindSafe(|| client.protocol_error(&error)));
    }

    /// Runs a client callback on the reader thread, reporting a panic.
    fn guard(&self, callback: &'static str, f: impl FnOnce(&dyn Client)) {
        let client = &*self.client;
        if panic::catch_unwind(AssertUnwindSafe(|| f(client))).is_err() {
            self.report(ProtocolError::ClientPanicked { callback });
        }
    }
}

/// A connection to an agent: the client end of ACP.
///
/// Calls block until the agent answers; share the connection behind an
/// [`Arc`] to call [`cancel`](Connection::cancel) from another thread while
/// a [`prompt`](Connection::prompt) waits, or use
/// [`start_prompt`](Connection::start_prompt). It is `Send` and `Sync`.
///
/// Dropping it closes the agent's input and, for a spawned agent, hands it
/// to a thread that waits
/// [`shutdown_grace`](ConnectionOptions::shutdown_grace) for it to exit,
/// then kills and reaps it: the drop itself does not block.
///
/// ```
/// use rich_acp::replay::{Transcript, connect};
/// use rich_acp::*;
///
/// struct Quiet;
/// impl Client for Quiet {
///     fn request_permission(
///         &self,
///         _: &RequestContext,
///         _: RequestPermissionRequest,
///     ) -> Result<RequestPermissionResponse, RpcError> {
///         Ok(RequestPermissionResponse::cancelled())
///     }
/// }
///
/// let transcript = Transcript::parse(
///     r#"{"client": {"id": 0, "method": "initialize"}}
/// {"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
/// {"client": {"id": 1, "method": "session/new", "params": {"cwd": "/w"}}}
/// {"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s1"}}}
/// {"client": {"id": 2, "method": "session/prompt"}}
/// {"agent": {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi"}}}}}
/// {"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#,
/// )?;
/// let (agent, replay) = connect(transcript, Quiet)?;
/// agent.initialize(InitializeRequest::new(
///     ClientCapabilities::none(),
///     Implementation::new("doc", "0.0.0"),
/// ))?;
/// let session = agent.new_session(NewSessionRequest::new("/w"))?;
/// let done = agent.prompt(PromptRequest::text(session.session_id, "Hello"))?;
/// assert_eq!(done.stop_reason, StopReason::EndTurn);
/// replay.finish()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Limits
///
/// What the agent sends is bounded by [`ConnectionOptions`]: the size of a
/// message, the length of a log line, how many of its requests are handled
/// at once. Control calls can be bounded in time; a prompt is not, as a
/// turn may be long. For an agent that hangs mid-turn:
/// [`cancel`](Connection::cancel) the session, wait a moment for the turn
/// to end, then [`shutdown`](Connection::shutdown).
pub struct Connection {
    shared: Arc<Shared>,
    child: Mutex<Option<Child>>,
    pid: Option<u32>,
}

impl Connection {
    /// Starts `command` as the agent, with its standard input and output
    /// piped to this connection, and the default [`ConnectionOptions`].
    /// Its standard error is read line by line into [`Client::agent_log`],
    /// so it never reaches the terminal.
    ///
    /// The agent's environment is the one `command` carries: by default
    /// the whole of this process's, which an agent usually needs (its API
    /// keys). This crate adds and removes nothing. The agent runs with
    /// this process's rights: see the crate docs' "What this crate
    /// enforces".
    pub fn spawn(command: Command, client: impl Client) -> Result<Connection, Error> {
        Connection::spawn_with(command, client, ConnectionOptions::default())
    }

    /// [`spawn`](Connection::spawn), with `options`.
    pub fn spawn_with(
        mut command: Command,
        client: impl Client,
        options: ConnectionOptions,
    ) -> Result<Connection, Error> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if options.detach {
            crate::detach::detach(&mut command);
        }
        let mut child = command.spawn()?;
        match Connection::attach(&mut child, Arc::new(client), options) {
            Ok(mut connection) => {
                connection.pid = Some(child.id());
                *lock(&connection.child) = Some(child);
                Ok(connection)
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }

    /// The connection over a spawned child's pipes.
    fn attach(
        child: &mut Child,
        client: Arc<dyn Client>,
        options: ConnectionOptions,
    ) -> Result<Connection, Error> {
        let missing = || Error::Io(io::Error::other("the agent's pipes were not opened"));
        let stdin: ChildStdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        let logs = Arc::clone(&client);
        let max_line = options.max_log_line_bytes;
        thread::Builder::new()
            .name("acp-agent-stderr".into())
            .spawn(move || read_log(stderr, &*logs, max_line))?;
        Connection::start(stdout, stdin, client, options)
    }

    /// A connection over any pair of streams, with the default
    /// [`ConnectionOptions`]: what the agent writes is read from `reader`,
    /// what the client sends goes to `writer`.
    pub fn from_streams(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        client: impl Client,
    ) -> Result<Connection, Error> {
        Connection::from_streams_with(reader, writer, client, ConnectionOptions::default())
    }

    /// [`from_streams`](Connection::from_streams), with `options`.
    pub fn from_streams_with(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        client: impl Client,
        options: ConnectionOptions,
    ) -> Result<Connection, Error> {
        Connection::start(reader, writer, Arc::new(client), options)
    }

    fn start(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        client: Arc<dyn Client>,
        options: ConnectionOptions,
    ) -> Result<Connection, Error> {
        let shared = Arc::new(Shared {
            writer: Mutex::new(Some(Box::new(writer))),
            ending: AtomicBool::new(false),
            pending: Mutex::new(HashMap::new()),
            abandoned: Mutex::new(VecDeque::new()),
            next_id: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            offered: Mutex::new(ClientCapabilities::none()),
            agent: Mutex::new(None),
            in_flight: Mutex::new(HashMap::new()),
            control_timeout: Mutex::new(options.control_timeout),
            options,
            client,
        });
        let reading = Arc::clone(&shared);
        thread::Builder::new()
            .name("acp-reader".into())
            .spawn(move || read_loop(reader, reading))?;
        Ok(Connection {
            shared,
            child: Mutex::new(None),
            pid: None,
        })
    }

    /// `initialize`: offers `request`'s protocol version (the newest this
    /// crate speaks) and capabilities.
    /// The capabilities offered here are the only ones the agent may use:
    /// a file or terminal request they do not cover is refused with
    /// "method not found" before the client sees it. An agent that answers
    /// with a version outside
    /// [`SUPPORTED_PROTOCOL_VERSIONS`](crate::SUPPORTED_PROTOCOL_VERSIONS),
    /// or newer than the one offered, is refused with
    /// [`Error::UnsupportedVersion`].
    pub fn initialize(&self, request: InitializeRequest) -> Result<InitializeResponse, Error> {
        *lock(&self.shared.offered) = request.client_capabilities.clone();
        let offered = request.protocol_version;
        let response: InitializeResponse = self.control(self.request("initialize", &request)?)?;
        let answered = response.protocol_version;
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&answered) || answered > offered {
            return Err(Error::UnsupportedVersion {
                offered,
                answered,
                supported: SUPPORTED_PROTOCOL_VERSIONS,
            });
        }
        *lock(&self.shared.agent) = Some(response.agent_capabilities.clone());
        Ok(response)
    }

    /// `authenticate` with one of the methods `initialize` advertised.
    pub fn authenticate(
        &self,
        method_id: impl Into<AuthMethodId>,
    ) -> Result<AuthenticateResponse, Error> {
        let request = AuthenticateRequest::new(method_id);
        self.control(self.request("authenticate", &request)?)
    }

    /// `session/new`.
    pub fn new_session(&self, request: NewSessionRequest) -> Result<NewSessionResponse, Error> {
        self.control(self.request("session/new", &request)?)
    }

    /// `session/load`: the history arrives as `session/update`
    /// notifications before this returns. Only for an agent that
    /// advertised `loadSession`: once `initialize` has said it did not, the
    /// call is refused here with "method not found", unsent, as the
    /// protocol forbids sending it.
    pub fn load_session(&self, request: LoadSessionRequest) -> Result<LoadSessionResponse, Error> {
        if lock(&self.shared.agent)
            .as_ref()
            .is_some_and(|agent| !agent.load_session)
        {
            return Err(Error::Rpc(RpcError::method_not_found("session/load")));
        }
        self.control(self.request("session/load", &request)?)
    }

    /// `session/set_mode`.
    pub fn set_session_mode(
        &self,
        request: SetSessionModeRequest,
    ) -> Result<SetSessionModeResponse, Error> {
        self.control(self.request("session/set_mode", &request)?)
    }

    /// `session/prompt`: sends the user's message and blocks until the turn
    /// ends. Updates arrive at [`Client::session_update`] meanwhile.
    pub fn prompt(&self, request: PromptRequest) -> Result<PromptResponse, Error> {
        self.start_prompt(request)?.wait()
    }

    /// `session/prompt` without waiting: the turn's end is the
    /// [`Pending`]'s answer.
    pub fn start_prompt(&self, request: PromptRequest) -> Result<Pending<PromptResponse>, Error> {
        self.request("session/prompt", &request)
    }

    /// `session/cancel`: asks the agent to stop the session's turn, which
    /// then ends with [`StopReason::Cancelled`](crate::StopReason). Every
    /// permission request of that session still unanswered is answered
    /// `cancelled` here, as the protocol requires, and its
    /// [`RequestContext`] is marked cancelled; the client's own answer to
    /// it, when it comes, is dropped.
    pub fn cancel(&self, session_id: &SessionId) -> Result<(), Error> {
        let notification = CancelNotification::new(session_id.clone());
        self.notify("session/cancel", &notification)?;
        let open: Vec<InFlight> = {
            let mut in_flight = lock(&self.shared.in_flight);
            let keys: Vec<String> = in_flight
                .iter()
                .filter(|(_, open)| open.permission.as_ref() == Some(session_id))
                .map(|(key, _)| key.clone())
                .collect();
            keys.iter()
                .filter_map(|key| in_flight.remove(key))
                .collect()
        };
        for permission in open {
            permission.cx.cancel();
            let answer = serde_json::to_value(RequestPermissionResponse::cancelled())?;
            self.shared.respond(permission.id, Ok(answer));
        }
        Ok(())
    }

    /// Bounds the control calls ([`initialize`](Connection::initialize),
    /// [`authenticate`](Connection::authenticate),
    /// [`new_session`](Connection::new_session),
    /// [`load_session`](Connection::load_session),
    /// [`set_session_mode`](Connection::set_session_mode)): each waits
    /// `timeout` for its answer, then fails with [`Error::Timeout`]
    /// (`None`: for ever). It starts as
    /// [`ConnectionOptions::control_timeout`]. A prompt is never bounded,
    /// as a valid turn may run for a long time. A timeout is not proof that
    /// the agent stopped working on the call: a late answer is dropped, and
    /// reported to [`Client::protocol_error`] as
    /// [`ProtocolError::LateAnswer`].
    pub fn set_control_timeout(&self, timeout: Option<Duration>) {
        *lock(&self.shared.control_timeout) = timeout;
    }

    /// Waits for a control call's answer, as
    /// [`set_control_timeout`](Connection::set_control_timeout) says. A
    /// call that times out is dropped, and with it its entry.
    fn control<R: DeserializeOwned>(&self, pending: Pending<R>) -> Result<R, Error> {
        let timeout = *lock(&self.shared.control_timeout);
        match timeout {
            None => pending.wait(),
            Some(timeout) => pending.wait_timeout(timeout),
        }
    }

    /// Sends a request and returns at once; [`Pending::wait`] reads the
    /// answer as `R`. For methods this crate has no call for (extensions
    /// start with `_`).
    pub fn request<R: DeserializeOwned>(
        &self,
        method: &str,
        params: &impl Serialize,
    ) -> Result<Pending<R>, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let params = serde_json::to_value(params)?;
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel();
        lock(&self.shared.pending).insert(id, sender);
        let pending = Pending {
            id,
            receiver,
            shared: Arc::downgrade(&self.shared),
            _answer: PhantomData,
        };
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(error) = self.shared.write(&message) {
            // Never sent: nothing to wait for, and no late answer to expect.
            lock(&self.shared.pending).remove(&id);
            return Err(error);
        }
        Ok(pending)
    }

    /// Sends a notification.
    pub fn notify(&self, method: &str, params: &impl Serialize) -> Result<(), Error> {
        let message = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": serde_json::to_value(params)?,
        });
        self.shared.write(&message)
    }

    /// The capabilities offered in `initialize` (none before it).
    pub fn client_capabilities(&self) -> ClientCapabilities {
        lock(&self.shared.offered).clone()
    }

    /// The agent's capabilities, once `initialize` has succeeded.
    pub fn agent_capabilities(&self) -> Option<AgentCapabilities> {
        lock(&self.shared.agent).clone()
    }

    /// Whether the agent has closed its output (or exited).
    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst)
    }

    /// A spawned agent's process id; `None` over streams. The connection
    /// kills and reaps only this, the direct child: an agent started
    /// through a launcher (`npx`, a `.cmd` shim, a Python entry point) may
    /// leave the real agent, and the MCP servers it started, running. A
    /// caller that needs the whole tree ended configures its `Command` (a
    /// process group of its own on Unix, a job object on Windows) and ends
    /// it by this id.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// How a spawned agent ended: its exit status once it has exited,
    /// waiting up to `wait` for it. `None` while it runs, after
    /// [`shutdown`](Connection::shutdown), or for a connection over
    /// streams. An agent that closes its output usually exits a moment
    /// later, so a short wait tells the two apart.
    pub fn exit_status(&self, wait: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + wait;
        loop {
            {
                let mut child = lock(&self.child);
                match child.as_mut()?.try_wait() {
                    Ok(Some(status)) => return Some(status),
                    Ok(None) => {}
                    Err(_) => return None,
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Closes the agent's input and waits up to `grace` for a spawned agent
    /// to exit, killing it after (the direct child: see
    /// [`pid`](Connection::pid)). Returns its exit status (`None` for a
    /// connection over streams). It always reaps the process. A message
    /// still being written to an agent that does not read does not hold it
    /// up: the input closes once that write ends.
    pub fn shutdown(&self, grace: Duration) -> Result<Option<ExitStatus>, Error> {
        self.shared.end_input();
        let Some(mut child) = lock(&self.child).take() else {
            return Ok(None);
        };
        Ok(Some(reap(&mut child, grace)?))
    }
}

/// Waits up to `grace` for `child` to exit, then kills it; reaps it either
/// way.
fn reap(child: &mut Child, grace: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + grace;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            return child.wait();
        }
        thread::sleep(Duration::from_millis(10));
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.shared.end_input();
        let Some(child) = lock(&self.child).take() else {
            return;
        };
        let grace = self.shared.options.shutdown_grace;
        // The reaper takes the child from the slot; if it cannot start, the
        // child is still there, and is killed and reaped here, without the
        // grace.
        let slot = Arc::new(Mutex::new(Some(child)));
        let reaping = Arc::clone(&slot);
        let started = thread::Builder::new()
            .name("acp-reaper".into())
            .spawn(move || {
                if let Some(mut child) = lock(&reaping).take() {
                    let _ = reap(&mut child, grace);
                }
            });
        if started.is_err()
            && let Some(mut child) = lock(&slot).take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("pid", &self.pid)
            .field("closed", &self.is_closed())
            .field("options", &self.shared.options)
            .finish_non_exhaustive()
    }
}

/// A request sent, its answer still to come. Dropping it stops waiting: an
/// answer that comes later is reported as [`ProtocolError::LateAnswer`].
///
/// `Send`, not `Sync`: it is consumed by [`wait`](Pending::wait).
#[must_use = "a request's answer is read with `wait`"]
pub struct Pending<R> {
    id: u64,
    receiver: Receiver<Reply>,
    shared: Weak<Shared>,
    _answer: PhantomData<fn() -> R>,
}

impl<R: DeserializeOwned> Pending<R> {
    /// The request's JSON-RPC id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Blocks until the agent answers, or the connection closes.
    pub fn wait(self) -> Result<R, Error> {
        match self.receiver.recv() {
            Ok(reply) => decode(reply),
            Err(_) => Err(Error::Closed),
        }
    }

    /// Blocks until the agent answers or `timeout` passes
    /// ([`Error::Timeout`], with the request still pending: wait again, or
    /// drop it).
    pub fn wait_timeout(&self, timeout: Duration) -> Result<R, Error> {
        match self.receiver.recv_timeout(timeout) {
            Ok(reply) => decode(reply),
            Err(RecvTimeoutError::Timeout) => Err(Error::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(Error::Closed),
        }
    }
}

impl<R> Drop for Pending<R> {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.abandon(self.id);
        }
    }
}

impl<R> std::fmt::Debug for Pending<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending").field("id", &self.id).finish()
    }
}

fn decode<R: DeserializeOwned>(reply: Reply) -> Result<R, Error> {
    Ok(serde_json::from_value(reply?)?)
}

/// Reads one line into `line`, keeping at most `max` bytes of it, and feeds
/// a line that goes past `max` to `over` whole (what was kept, then the
/// rest as it comes). Returns the line's whole length, its newline
/// included, or `None` at the end of the stream.
fn read_bounded(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    max: usize,
    mut over: impl FnMut(&[u8]),
) -> io::Result<Option<usize>> {
    line.clear();
    let mut total = 0usize;
    loop {
        let buffer = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if buffer.is_empty() {
            return Ok((total > 0).then_some(total));
        }
        let (chunk, done) = match buffer.iter().position(|&b| b == b'\n') {
            Some(end) => (&buffer[..=end], true),
            None => (buffer, false),
        };
        let was_over = total > max;
        total = total.saturating_add(chunk.len());
        let room = max.saturating_sub(line.len());
        let kept = chunk.len().min(room);
        line.extend_from_slice(&chunk[..kept]);
        if total > max {
            if !was_over {
                over(line);
            }
            over(&chunk[kept..]);
        }
        let used = chunk.len();
        reader.consume(used);
        if done {
            return Ok(Some(total));
        }
    }
}

/// The agent's standard error, line by line, into [`Client::agent_log`].
fn read_log(stderr: impl Read, client: &dyn Client, max: usize) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    while let Ok(Some(total)) = read_bounded(&mut reader, &mut line, max, |_| {}) {
        let text = String::from_utf8_lossy(&line);
        let mut text = text.trim_end_matches(['\r', '\n']).to_owned();
        if total > max {
            // A character cut in two reads as U+FFFD: dropped, then marked.
            text.truncate(text.trim_end_matches(char::REPLACEMENT_CHARACTER).len());
            text.push('…');
        }
        let _ = panic::catch_unwind(AssertUnwindSafe(|| client.agent_log(&text)));
    }
}

fn read_loop(reader: impl Read, shared: Arc<Shared>) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let max = shared.options.max_message_bytes;
    loop {
        let mut scan = Scan::default();
        let total = match read_bounded(&mut reader, &mut line, max, |bytes| scan.feed(bytes)) {
            Ok(Some(total)) => total,
            Ok(None) | Err(_) => break,
        };
        if total > max {
            oversized(&shared, &scan, total);
            continue;
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(text) {
            Ok(message) => route(&shared, message),
            Err(source) => shared.report(ProtocolError::NotJson { source }),
        }
    }
    shared.close();
    shared.guard("disconnected", |client| client.disconnected());
}

/// A message past the size limit: reported, a request answered, a call
/// waiting on it woken.
fn oversized(shared: &Shared, scan: &Scan, bytes: usize) {
    let limit = shared.options.max_message_bytes;
    if let Some(id) = scan.id() {
        if scan.has_method {
            shared.respond(
                id,
                Err(RpcError::new(
                    RpcError::INVALID_REQUEST,
                    format!("the message is larger than {limit} bytes"),
                )),
            );
        } else if let Some(sender) = id.as_u64().and_then(|id| lock(&shared.pending).remove(&id)) {
            let _ = sender.send(Err(Error::Protocol(ProtocolError::Oversized {
                bytes,
                limit,
            })));
        }
    }
    shared.report(ProtocolError::Oversized { bytes, limit });
}

/// The top level of a JSON object read byte by byte, keeping only its `id`
/// (a scalar, up to 128 bytes) and whether it has a `method`: what an
/// oversized message is answered by, without holding it.
#[derive(Default)]
struct Scan {
    depth: u32,
    in_string: bool,
    escaped: bool,
    expect_key: bool,
    in_key: bool,
    key: Vec<u8>,
    in_id: bool,
    id: Vec<u8>,
    id_whole: bool,
    has_method: bool,
}

impl Scan {
    const KEY_MAX: usize = 16;
    const ID_MAX: usize = 128;

    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.byte(byte);
        }
    }

    fn keep(&mut self, byte: u8) {
        if self.in_key {
            if self.key.len() <= Self::KEY_MAX {
                self.key.push(byte);
            }
        } else if self.in_id && self.id.len() <= Self::ID_MAX {
            self.id.push(byte);
        }
    }

    fn end_value(&mut self) {
        if self.in_id {
            self.in_id = false;
            self.id_whole = true;
        }
    }

    fn byte(&mut self, byte: u8) {
        if self.in_string {
            if self.escaped {
                self.escaped = false;
            } else if byte == b'\\' {
                self.escaped = true;
            } else if byte == b'"' {
                self.in_string = false;
                if self.in_key {
                    self.in_key = false;
                    return;
                }
            }
            self.keep(byte);
            return;
        }
        match byte {
            b'"' => {
                self.in_string = true;
                if self.depth == 1 && self.expect_key {
                    self.expect_key = false;
                    self.in_key = true;
                    self.key.clear();
                } else {
                    self.keep(byte);
                }
            }
            b'{' | b'[' => {
                self.depth = self.depth.saturating_add(1);
                if self.depth == 1 && byte == b'{' {
                    self.expect_key = true;
                }
                if self.in_id {
                    // Not a scalar: no id to answer by.
                    self.in_id = false;
                    self.id.clear();
                }
            }
            b'}' | b']' => {
                if self.depth == 1 {
                    self.end_value();
                }
                self.depth = self.depth.saturating_sub(1);
            }
            b':' if self.depth == 1 => match self.key.as_slice() {
                b"id" => {
                    self.in_id = true;
                    self.id_whole = false;
                    self.id.clear();
                }
                b"method" => self.has_method = true,
                _ => {}
            },
            b',' if self.depth == 1 => {
                self.end_value();
                self.expect_key = true;
            }
            b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => self.keep(byte),
        }
    }

    /// The id, if it was read whole and is a number or a string.
    fn id(&self) -> Option<Value> {
        if !self.id_whole || self.id.len() > Self::ID_MAX {
            return None;
        }
        serde_json::from_slice::<Value>(&self.id)
            .ok()
            .filter(|id| id.is_number() || id.is_string())
    }
}

fn route(shared: &Arc<Shared>, mut message: Value) {
    let Some(object) = message.as_object_mut() else {
        shared.report(ProtocolError::NotJsonRpc);
        return;
    };
    let id = object.remove("id");
    let method = object
        .remove("method")
        .and_then(|m| m.as_str().map(str::to_owned));
    let params = object.remove("params").unwrap_or(Value::Null);
    match (method, id) {
        (Some(method), Some(id)) => incoming_request(shared, id, method, params),
        (Some(method), None) => incoming_notification(shared, &method, params),
        (None, Some(id)) => {
            let reply = match (object.remove("result"), object.remove("error")) {
                (_, Some(error)) => Err(Error::Rpc(
                    serde_json::from_value(error)
                        .unwrap_or_else(|_| RpcError::internal("the agent sent a malformed error")),
                )),
                (Some(result), None) => Ok(result),
                (None, None) => Ok(Value::Null),
            };
            let sender = id.as_u64().and_then(|id| lock(&shared.pending).remove(&id));
            match sender {
                Some(sender) => {
                    let _ = sender.send(reply);
                }
                None => {
                    let late = id
                        .as_u64()
                        .filter(|id| lock(&shared.abandoned).contains(id));
                    shared.report(match late {
                        Some(id) => ProtocolError::LateAnswer { id },
                        None => ProtocolError::UnknownResponse { id },
                    });
                }
            }
        }
        (None, None) => shared.report(ProtocolError::NotJsonRpc),
    }
}

fn incoming_notification(shared: &Shared, method: &str, params: Value) {
    match method {
        "session/update" => match session_notification(params) {
            Ok((notification, skipped)) => {
                for (path, source) in skipped {
                    shared.report(ProtocolError::Skipped {
                        method: method.to_owned(),
                        path,
                        source,
                    });
                }
                shared.guard("session_update", |client| {
                    client.session_update(notification)
                });
            }
            Err(source) => shared.report(ProtocolError::BadParams {
                method: method.to_owned(),
                source,
            }),
        },
        // The agent withdrawing a request of its own: its handler is told
        // through its context, and still answers in the end, which the
        // protocol allows.
        "$/cancel_request" => {
            if let Some(id) = params.get("requestId") {
                let key = id.to_string();
                if let Some(open) = lock(&shared.in_flight).get(&key) {
                    open.cx.cancel();
                }
            }
        }
        _ => shared.guard("ext_notification", |client| {
            client.ext_notification(method, params)
        }),
    }
}

/// Checks that an element of a list reads as its type.
type Fits = fn(&Value) -> Option<serde_json::Error>;

/// A `session/update`'s parameters, read. When the whole does not fit, an
/// element of a list that does not fit its type (one `diff` without
/// `newText` among a tool call's content, say) is taken out and the rest
/// read again: the elements taken out are returned with where they were
/// (a JSON pointer) and why.
fn session_notification(
    params: Value,
) -> Result<(SessionNotification, Vec<(String, serde_json::Error)>), serde_json::Error> {
    let error = match SessionNotification::deserialize(&params) {
        Ok(notification) => return Ok((notification, Vec::new())),
        Err(error) => error,
    };
    let mut params = params;
    let mut skipped = Vec::new();
    if let Some(update) = params.get_mut("update").and_then(Value::as_object_mut) {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let lists: &[(&str, Fits)] = match kind.as_str() {
            "tool_call" | "tool_call_update" => &[
                ("content", fits::<ToolCallContent>),
                ("locations", fits::<ToolCallLocation>),
            ],
            "plan" => &[("entries", fits::<PlanEntry>)],
            "available_commands_update" => &[("availableCommands", fits::<AvailableCommand>)],
            _ => &[],
        };
        for (field, check) in lists {
            let Some(items) = update.get_mut(*field).and_then(Value::as_array_mut) else {
                continue;
            };
            let mut kept = Vec::with_capacity(items.len());
            for (index, item) in items.drain(..).enumerate() {
                match check(&item) {
                    None => kept.push(item),
                    Some(source) => skipped.push((format!("/update/{field}/{index}"), source)),
                }
            }
            *items = kept;
        }
    }
    if skipped.is_empty() {
        return Err(error);
    }
    SessionNotification::deserialize(&params).map(|notification| (notification, skipped))
}

/// Why `item` does not read as a `T`, if it does not.
fn fits<T: DeserializeOwned>(item: &Value) -> Option<serde_json::Error> {
    T::deserialize(item).err()
}

const PERMISSION: &str = "session/request_permission";

fn incoming_request(shared: &Arc<Shared>, id: Value, method: String, params: Value) {
    if !lock(&shared.offered).allows(&method) {
        shared.respond(id, Err(RpcError::method_not_found(&method)));
        return;
    }
    let key = id.to_string();
    let cx = RequestContext::new(id.clone(), method.clone());
    {
        let mut in_flight = lock(&shared.in_flight);
        if in_flight.contains_key(&key) {
            drop(in_flight);
            shared.respond(
                id.clone(),
                Err(RpcError::new(
                    RpcError::INVALID_REQUEST,
                    "a request with this id is still open",
                )),
            );
            shared.report(ProtocolError::DuplicateId { id });
            return;
        }
        if in_flight.len() >= shared.options.max_concurrent_requests {
            drop(in_flight);
            shared.respond(id, Err(RpcError::internal("too many requests")));
            return;
        }
        let permission = (method == PERMISSION).then(|| {
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .map(SessionId::from)
                .unwrap_or_default()
        });
        in_flight.insert(
            key.clone(),
            InFlight {
                id: id.clone(),
                cx: cx.clone(),
                permission,
            },
        );
    }
    let handling = Arc::clone(shared);
    let handled_key = key.clone();
    let spawned = thread::Builder::new()
        .name("acp-request".into())
        .spawn(move || {
            let client = &*handling.client;
            let reply =
                panic::catch_unwind(AssertUnwindSafe(|| dispatch(client, &cx, &method, params)))
                    .unwrap_or_else(|_| {
                        handling.report(ProtocolError::ClientPanicked {
                            callback: callback_name(&method),
                        });
                        Err(RpcError::internal(
                            "the client failed to handle the request",
                        ))
                    });
            // Answered already (a cancelled permission request): dropped.
            let Some(open) = lock(&handling.in_flight).remove(&handled_key) else {
                return;
            };
            handling.respond(open.id, reply);
        });
    if spawned.is_err()
        && let Some(open) = lock(&shared.in_flight).remove(&key)
    {
        shared.respond(
            open.id,
            Err(RpcError::internal("the client could not start a handler")),
        );
    }
}

fn call<P: DeserializeOwned, R: Serialize>(
    params: Value,
    handler: impl FnOnce(P) -> Result<R, RpcError>,
) -> Result<Value, RpcError> {
    let params = serde_json::from_value(params)
        .map_err(|error| RpcError::invalid_params(error.to_string()))?;
    let result = handler(params)?;
    serde_json::to_value(result).map_err(|error| RpcError::internal(error.to_string()))
}

fn callback_name(method: &str) -> &'static str {
    match method {
        PERMISSION => "request_permission",
        "fs/read_text_file" => "read_text_file",
        "fs/write_text_file" => "write_text_file",
        "terminal/create" => "create_terminal",
        "terminal/output" => "terminal_output",
        "terminal/wait_for_exit" => "wait_for_terminal_exit",
        "terminal/kill" => "kill_terminal",
        "terminal/release" => "release_terminal",
        _ => "ext_method",
    }
}

fn dispatch(
    client: &dyn Client,
    cx: &RequestContext,
    method: &str,
    params: Value,
) -> Result<Value, RpcError> {
    match method {
        PERMISSION => call(params, |p| client.request_permission(cx, p)),
        "fs/read_text_file" => call(params, |p| client.read_text_file(cx, p)),
        "fs/write_text_file" => call(params, |p| client.write_text_file(cx, p)),
        "terminal/create" => call(params, |p| client.create_terminal(cx, p)),
        "terminal/output" => call(params, |p| client.terminal_output(cx, p)),
        "terminal/wait_for_exit" => call(params, |p| client.wait_for_terminal_exit(cx, p)),
        "terminal/kill" => call(params, |p| client.kill_terminal(cx, p)),
        "terminal/release" => call(params, |p| client.release_terminal(cx, p)),
        _ => client.ext_method(cx, method, params),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanned(text: &str) -> Scan {
        let mut scan = Scan::default();
        scan.feed(text.as_bytes());
        scan
    }

    #[test]
    fn the_scan_finds_the_top_level_id_and_method() {
        let scan =
            scanned(r#"{"jsonrpc":"2.0","params":{"id":9,"method":"x"},"id":"a\"b","method":"m"}"#);
        assert_eq!(scan.id(), Some(Value::from("a\"b")));
        assert!(scan.has_method);
        let scan = scanned(r#"{"id": 12 , "result": {"method": 1}}"#);
        assert_eq!(scan.id(), Some(Value::from(12)));
        assert!(!scan.has_method);
        assert_eq!(scanned(r#"{"id": [1], "method": "m"}"#).id(), None);
        assert_eq!(scanned(r#"{"id": 1"#).id(), None);
    }

    #[test]
    fn a_long_line_is_cut_and_measured() {
        let mut reader = io::Cursor::new(b"abcdefgh\nij\n".to_vec());
        let mut line = Vec::new();
        let mut over = Vec::new();
        let total = read_bounded(&mut reader, &mut line, 4, |b| over.extend_from_slice(b));
        assert_eq!(total.unwrap(), Some(9));
        assert_eq!(line, b"abcd");
        assert_eq!(over, b"abcdefgh\n");
        let total = read_bounded(&mut reader, &mut line, 4, |_| panic!("not over"));
        assert_eq!(total.unwrap(), Some(3));
        assert_eq!(line, b"ij\n");
        assert_eq!(
            read_bounded(&mut reader, &mut line, 4, |_| {}).unwrap(),
            None
        );
    }
}
