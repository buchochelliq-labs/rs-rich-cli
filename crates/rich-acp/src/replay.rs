//! A fake agent that replays a recorded transcript: for testing a client,
//! or showing an app, with no agent installed and no network.
//!
//! A transcript is JSON Lines, one step per line:
//!
//! - `{"agent": {...}}`: the agent writes this message;
//! - `{"client": {...}}`: the client must send a message that
//!   [`matches()`] this one (every field given must be equal; fields left
//!   out are not checked);
//! - `{"raw": "..."}`: the agent writes this text as a line, as is (for
//!   messages that are not JSON);
//! - `{"quiet": ms}`: the client must send nothing for this long;
//! - `{"close": "input"}`: the agent stops reading, as one that closed
//!   its standard input: what the client sent that the agent had not yet
//!   read is dropped unread, and whatever it sends from then on fails to
//!   write;
//! - `{"close": "output"}`: the agent closes its output, as one that
//!   exited: the client sees the connection close;
//! - `{"note": "..."}`: ignored.
//!
//! The first line may name the format, `{"transcript": 1}`, so that a newer
//! format is refused up front. The format is a promise, written down in
//! [`docs/formats/acp-transcript.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/formats/acp-transcript.md),
//! and the crate's recorded fixtures must replay in every 1.x release.
//! Reading is strict: an unknown step is an error at
//! [`Transcript::parse`], naming the step, rather than a step skipped (a
//! test that skipped one would pass without checking it).
//!
//! After the last step the agent's output stays open, as a real agent's
//! does between turns, until the [`FakeAgent`] is finished or dropped.
//!
//! [`Transcript::var`] replaces a placeholder (`$WORKSPACE`, say) in every
//! string of the transcript, so a recording can name the test's own
//! directory.
//!
//! ```
//! use rich_acp::replay::{Transcript, connect};
//! use rich_acp::*;
//!
//! struct Quiet;
//! impl Client for Quiet {
//!     fn request_permission(
//!         &self,
//!         _: &RequestContext,
//!         _: RequestPermissionRequest,
//!     ) -> Result<RequestPermissionResponse, RpcError> {
//!         Ok(RequestPermissionResponse::cancelled())
//!     }
//! }
//!
//! let transcript = Transcript::parse(
//!     r#"{"client": {"method": "initialize"}}
//! {"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}"#,
//! )
//! .unwrap();
//! let (agent, replay) = connect(transcript, Quiet).unwrap();
//! agent
//!     .initialize(InitializeRequest::new(
//!         ClientCapabilities::none(),
//!         Implementation::new("doc", "0.0.0"),
//!     ))
//!     .unwrap();
//! replay.finish().unwrap();
//! ```

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::num::NonZeroUsize;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::client::Client;
use crate::connection::{Connection, ConnectionOptions};
use crate::error::{Error, visible};

/// How long a `client` step waits for the client's message by default.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(10);

/// The newest transcript format this crate reads: what the optional first
/// line `{"transcript": 1}` names.
pub const TRANSCRIPT_VERSION: u64 = 1;

/// The step kinds of format 1.
const STEPS: &[&str] = &["agent", "client", "raw", "quiet", "close", "note"];

/// A recorded conversation, parsed: the steps a fake agent replays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    steps: Vec<Value>,
}

impl Transcript {
    /// Parses JSON Lines, one step per line; blank lines are skipped. The
    /// first line may name the format (`{"transcript": 1}`).
    ///
    /// Strict: a step this version does not know, a format newer than
    /// [`TRANSCRIPT_VERSION`], or a step of the wrong shape is an error
    /// here, before anything replays ([`ReplayErrorKind::UnknownStep`],
    /// [`UnsupportedVersion`](ReplayErrorKind::UnsupportedVersion),
    /// [`Malformed`](ReplayErrorKind::Malformed)). A test that skipped a step
    /// would pass without checking it.
    pub fn parse(text: &str) -> Result<Transcript, ReplayError> {
        let mut steps = Vec::new();
        let mut lines = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .peekable();
        if let Some(first) = lines.peek()
            && let Ok(Value::Object(header)) = serde_json::from_str::<Value>(first)
            && let Some(version) = header.get("transcript")
        {
            lines.next();
            match version.as_u64() {
                Some(version) if (1..=TRANSCRIPT_VERSION).contains(&version) => {}
                _ => {
                    return Err(ReplayError::new(
                        None,
                        ReplayErrorKind::UnsupportedVersion,
                        format!(
                            "transcript format {version}: this rs-rich-acp reads format \
                             {TRANSCRIPT_VERSION}; a newer rs-rich-acp is needed"
                        ),
                    ));
                }
            }
        }
        for (index, line) in lines.enumerate() {
            let step = NonZeroUsize::new(index + 1);
            let value: Value = serde_json::from_str(line).map_err(|e| {
                ReplayError::new(step, ReplayErrorKind::Malformed, format!("not JSON: {e}"))
            })?;
            check_step(&value).map_err(|(kind, message)| ReplayError::new(step, kind, message))?;
            steps.push(value);
        }
        Ok(Transcript { steps })
    }

    /// Reads and parses the file at `path`.
    pub fn read(path: impl AsRef<std::path::Path>) -> Result<Transcript, ReplayError> {
        let text = std::fs::read_to_string(path.as_ref()).map_err(|error| {
            ReplayError::new(None, ReplayErrorKind::Io, error.to_string()).with_source(error)
        })?;
        Transcript::parse(&text)
    }

    /// Replaces `name` with `value` in every string of every step.
    #[must_use]
    pub fn var(mut self, name: &str, value: &str) -> Transcript {
        fn walk(value: &mut Value, name: &str, with: &str) {
            match value {
                Value::String(text) if text.contains(name) => *text = text.replace(name, with),
                Value::Array(items) => items.iter_mut().for_each(|v| walk(v, name, with)),
                Value::Object(map) => map.values_mut().for_each(|v| walk(v, name, with)),
                _ => {}
            }
        }
        for step in &mut self.steps {
            walk(step, name, value);
        }
        self
    }

    /// The steps, as parsed.
    pub fn steps(&self) -> &[Value] {
        &self.steps
    }

    /// How many steps there are.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Whether `step` is one step of format 1, of the right shape.
fn check_step(step: &Value) -> Result<(), (ReplayErrorKind, String)> {
    let malformed = |message: String| (ReplayErrorKind::Malformed, message);
    let Some(object) = step.as_object() else {
        return Err(malformed("a step must be an object".into()));
    };
    let mut keys = object.keys();
    let (Some(key), None) = (keys.next(), keys.next()) else {
        return Err(malformed("a step has exactly one key".into()));
    };
    if !STEPS.contains(&key.as_str()) {
        return Err((
            ReplayErrorKind::UnknownStep,
            format!(
                "unknown step {:?}: it needs a newer rs-rich-acp (this one knows {})",
                key,
                STEPS.join(", ")
            ),
        ));
    }
    let value = &object[key];
    let fits = match key.as_str() {
        "agent" | "client" => value.is_object(),
        "raw" | "note" => value.is_string(),
        "quiet" => value.is_u64(),
        _ => matches!(value.as_str(), Some("input" | "output")),
    };
    if fits {
        Ok(())
    } else {
        Err(malformed(format!(
            "a {key:?} step of the wrong shape: {value}"
        )))
    }
}

/// What went wrong in a replay, or in reading a transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReplayErrorKind {
    /// The transcript could not be read.
    Io,
    /// A line is not JSON, or a step not of its kind's shape.
    Malformed,
    /// A step this version does not know: a newer rs-rich-acp is needed.
    UnknownStep,
    /// A transcript format newer than [`TRANSCRIPT_VERSION`].
    UnsupportedVersion,
    /// The client sent something else than the step expected, or sent
    /// something during a `quiet` step.
    Mismatch,
    /// Nothing came in time for a `client` step.
    Timeout,
    /// The client closed its end before a `client` step.
    ClientClosed,
    /// The agent's output could not be written (closed, or the client
    /// gone).
    Output,
    /// The fake agent's thread panicked.
    Panicked,
}

/// Why a replay stopped short, or a transcript was refused: the step and
/// what went wrong. `Display` makes control and format characters visible.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ReplayError {
    /// The step, counted from 1 among the transcript's steps (the format
    /// line and blank lines not counted); `None` when no step is to blame
    /// (the file, the format, a panic).
    pub step: Option<NonZeroUsize>,
    /// What sort of failure.
    pub kind: ReplayErrorKind,
    /// What happened.
    pub message: String,
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
}

impl ReplayError {
    fn new(step: Option<NonZeroUsize>, kind: ReplayErrorKind, message: String) -> ReplayError {
        ReplayError {
            step,
            kind,
            message,
            source: None,
        }
    }

    fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Arc::new(source));
        self
    }
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.step {
            Some(step) => write!(f, "step {step}: {}", visible(&self.message)),
            None => f.write_str(&visible(&self.message)),
        }
    }
}

impl std::error::Error for ReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

/// What the replay thread hands back: how it went, and the agent's output
/// while it is still open.
type Replayed = (Result<(), ReplayError>, Option<Box<dyn Write + Send>>);

/// A fake agent replaying a transcript on a thread of its own. Its output
/// stays open after the last step until it is finished or dropped.
pub struct FakeAgent {
    replay: JoinHandle<Replayed>,
}

impl std::fmt::Debug for FakeAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeAgent")
            .field("finished", &self.replay.is_finished())
            .finish_non_exhaustive()
    }
}

impl FakeAgent {
    /// Waits for the transcript to end, closes the agent's output, and
    /// says whether every step replayed.
    pub fn finish(self) -> Result<(), ReplayError> {
        match self.replay.join() {
            Ok((result, output)) => {
                drop(output);
                result
            }
            Err(_) => Err(ReplayError::new(
                None,
                ReplayErrorKind::Panicked,
                "the fake agent panicked".into(),
            )),
        }
    }

    /// Whether the transcript has ended (or failed).
    pub fn is_finished(&self) -> bool {
        self.replay.is_finished()
    }
}

/// How [`connect_with`] replays a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReplayOptions {
    /// How long a `client` step waits for the client's message:
    /// [`STEP_TIMEOUT`] by default, or for ever with `None` (a person
    /// typing the prompts the transcript expects).
    pub step_timeout: Option<Duration>,
    /// The client's connection to the fake agent.
    pub connection: ConnectionOptions,
}

impl Default for ReplayOptions {
    fn default() -> ReplayOptions {
        ReplayOptions {
            step_timeout: Some(STEP_TIMEOUT),
            connection: ConnectionOptions::default(),
        }
    }
}

impl ReplayOptions {
    /// Each `client` step waits `timeout` ([`ReplayOptions::step_timeout`]).
    #[must_use]
    pub fn step_timeout(mut self, timeout: Option<Duration>) -> ReplayOptions {
        self.step_timeout = timeout;
        self
    }

    /// The client's connection uses `options`.
    #[must_use]
    pub fn connection(mut self, options: ConnectionOptions) -> ReplayOptions {
        self.connection = options;
        self
    }
}

/// Starts a fake agent replaying `transcript`, and a connection from
/// `client` to it over in-process pipes, with the default
/// [`ReplayOptions`].
pub fn connect(
    transcript: Transcript,
    client: impl Client,
) -> Result<(Connection, FakeAgent), Error> {
    connect_with(transcript, client, ReplayOptions::default())
}

/// [`connect`], with `options`.
pub fn connect_with(
    transcript: Transcript,
    client: impl Client,
    options: ReplayOptions,
) -> Result<(Connection, FakeAgent), Error> {
    let timeout = options.step_timeout;
    let (from_agent, to_client) = std::io::pipe()?;
    let (from_client, to_agent) = std::io::pipe()?;
    let (lines, received) = mpsc::channel();
    thread::Builder::new()
        .name("acp-replay-input".into())
        .spawn(move || {
            let mut reader = BufReader::new(from_client);
            let mut line = String::new();
            while matches!(reader.read_line(&mut line), Ok(n) if n > 0) {
                if lines.send(line.clone()).is_err() {
                    break;
                }
                line.clear();
            }
        })?;
    let steps = transcript.steps;
    let gate = Arc::new(Mutex::new(Gate::default()));
    let input = Input {
        pipe: to_agent,
        gate: Arc::clone(&gate),
    };
    let replay = thread::Builder::new()
        .name("acp-replay".into())
        .spawn(move || {
            let mut output: Option<Box<dyn Write + Send>> = Some(Box::new(to_client));
            let mut inbox = Inbox {
                received,
                taken: 0,
                unread: 0,
            };
            let result = replay(steps, &mut output, &mut inbox, timeout, &gate);
            (result, output)
        })?;
    let connection = Connection::from_streams_with(from_agent, input, client, options.connection)?;
    Ok((connection, FakeAgent { replay }))
}

/// Whether the fake agent's input is closed, and how much the client had
/// written to it. A client write and a `close` step each take it whole,
/// so a line is either written before the close or refused after it,
/// never half of each.
#[derive(Default)]
struct Gate {
    closed: bool,
    /// Lines written, each ended by a newline.
    lines: u64,
    /// Whether a line is half written (its newline not yet sent).
    partial: bool,
}

impl Gate {
    fn lock(gate: &Mutex<Gate>) -> std::sync::MutexGuard<'_, Gate> {
        gate.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The fake agent's standard input, as the client writes it: it fails
/// once a `close` step has closed it.
struct Input<W> {
    pipe: W,
    gate: Arc<Mutex<Gate>>,
}

impl<W: Write> Write for Input<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut gate = Gate::lock(&self.gate);
        if gate.closed {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the agent closed its input",
            ));
        }
        let n = self.pipe.write(buf)?;
        let written = &buf[..n];
        gate.lines += written.iter().filter(|&&b| b == b'\n').count() as u64;
        if let Some(&last) = written.last() {
            gate.partial = last != b'\n';
        }
        Ok(n)
    }

    // A pipe holds nothing back to flush: what was written is the
    // agent's, closed or not.
    fn flush(&mut self) -> std::io::Result<()> {
        self.pipe.flush()
    }
}

/// What the client sent, line by line, as the fake agent reads it.
struct Inbox {
    received: Receiver<String>,
    /// Lines taken from `received` so far.
    taken: u64,
    /// Lines still to come that were written before the agent closed its
    /// input: it never read them, so they are dropped.
    unread: u64,
}

impl Inbox {
    /// Closes the agent's input: from now on the client's writes fail,
    /// and what it wrote that the agent has not read is dropped. Which of
    /// the client's lines get in before the close is down to timing; once
    /// closed, none reach a later step either way.
    fn close(&mut self, gate: &Mutex<Gate>) {
        let mut gate = Gate::lock(gate);
        gate.closed = true;
        let written = gate.lines + u64::from(gate.partial);
        self.unread = written.saturating_sub(self.taken);
    }

    /// The next line the agent reads, waiting up to `timeout` (`None`:
    /// for ever).
    fn recv(&mut self, timeout: Option<Duration>) -> Result<String, RecvTimeoutError> {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        loop {
            let line = match deadline {
                Some(deadline) => self
                    .received
                    .recv_timeout(deadline.saturating_duration_since(Instant::now())),
                None => self
                    .received
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            }?;
            self.taken += 1;
            if self.unread == 0 {
                return Ok(line);
            }
            self.unread -= 1;
        }
    }
}

fn replay(
    steps: Vec<Value>,
    output: &mut Option<Box<dyn Write + Send>>,
    inbox: &mut Inbox,
    timeout: Option<Duration>,
    gate: &Mutex<Gate>,
) -> Result<(), ReplayError> {
    for (n, step) in steps.into_iter().enumerate() {
        let n = NonZeroUsize::new(n + 1);
        let fail = |kind: ReplayErrorKind, message: String| ReplayError::new(n, kind, message);
        let line = match (step.get("agent"), step.get("raw").and_then(Value::as_str)) {
            (Some(message), _) => Some(message.to_string()),
            (None, Some(raw)) => Some(raw.to_string()),
            (None, None) => None,
        };
        if let Some(line) = line {
            let out = output.as_mut().ok_or_else(|| {
                fail(
                    ReplayErrorKind::Output,
                    "the agent's output is closed".into(),
                )
            })?;
            writeln!(out, "{line}").map_err(|e| fail(ReplayErrorKind::Output, e.to_string()))?;
            out.flush()
                .map_err(|e| fail(ReplayErrorKind::Output, e.to_string()))?;
        } else if let Some(expected) = step.get("client") {
            let line = match inbox.recv(timeout) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(fail(
                        ReplayErrorKind::Timeout,
                        format!("nothing came, expected {expected}"),
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(fail(
                        ReplayErrorKind::ClientClosed,
                        format!("the client closed, expected {expected}"),
                    ));
                }
            };
            let actual: Value = serde_json::from_str(&line)
                .map_err(|e| fail(ReplayErrorKind::Mismatch, format!("not JSON ({e}): {line}")))?;
            if !matches(expected, &actual) {
                return Err(fail(
                    ReplayErrorKind::Mismatch,
                    format!("\n expected {expected}\n      got {actual}"),
                ));
            }
        } else if let Some(ms) = step.get("quiet").and_then(Value::as_u64) {
            if let Ok(line) = inbox.recv(Some(Duration::from_millis(ms))) {
                return Err(fail(
                    ReplayErrorKind::Mismatch,
                    format!("expected nothing, got {}", line.trim()),
                ));
            }
        } else if let Some(what) = step.get("close") {
            match what.as_str() {
                Some("input") => inbox.close(gate),
                Some("output") => drop(output.take()),
                _ => {
                    return Err(fail(
                        ReplayErrorKind::Malformed,
                        format!("close \"input\" or \"output\", not {what}"),
                    ));
                }
            }
        } else if step.get("note").is_none() {
            return Err(fail(
                ReplayErrorKind::UnknownStep,
                format!("unknown step {step}"),
            ));
        }
    }
    Ok(())
}

/// Whether every field of `expected` is in `actual` with the same value
/// (recursively for objects; arrays and scalars exactly).
pub fn matches(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => expected
            .iter()
            .all(|(key, value)| actual.get(key).is_some_and(|actual| matches(value, actual))),
        (Value::Array(expected), Value::Array(actual)) => {
            expected.len() == actual.len()
                && expected.iter().zip(actual).all(|(e, a)| matches(e, a))
        }
        _ => expected == actual,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inbox() -> (Inbox, mpsc::Sender<String>) {
        let (tx, received) = mpsc::channel();
        let inbox = Inbox {
            received,
            taken: 0,
            unread: 0,
        };
        (inbox, tx)
    }

    /// What the client wrote before the agent closed its input, but the
    /// agent had not read, is dropped however late it arrives; nothing
    /// can be written after.
    #[test]
    fn closing_the_input_drops_what_was_not_read() {
        let gate = Arc::new(Mutex::new(Gate::default()));
        let mut input = Input {
            pipe: Vec::new(),
            gate: Arc::clone(&gate),
        };
        let (mut inbox, tx) = inbox();
        input.write_all(b"read\n").unwrap();
        tx.send("read\n".into()).unwrap();
        assert_eq!(inbox.recv(Some(Duration::ZERO)).unwrap(), "read\n");
        input.write_all(b"unread\nhalf").unwrap();
        inbox.close(&gate);
        let refused = input.write_all(b" a line\n").unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::BrokenPipe);
        // The pipe's reader hands the lines over only now.
        tx.send("unread\n".into()).unwrap();
        tx.send("half".into()).unwrap();
        let quiet = inbox.recv(Some(Duration::from_millis(10)));
        assert_eq!(quiet, Err(RecvTimeoutError::Timeout));
    }

    #[test]
    fn closing_with_nothing_unread_drops_nothing() {
        let gate = Mutex::new(Gate::default());
        let (mut inbox, tx) = inbox();
        inbox.close(&gate);
        tx.send("after\n".into()).unwrap();
        assert_eq!(inbox.recv(None).unwrap(), "after\n");
    }
}
