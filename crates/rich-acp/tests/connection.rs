//! The JSON-RPC layer's bounds and robustness: oversized messages, the
//! request limit, duplicate ids, the agent withdrawing a request, panics in
//! the client, list elements that do not fit, and the agent process.

mod support;

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rich_acp::replay::{ReplayOptions, Transcript, connect_with};
use rich_acp::*;

/// A client whose permission handler waits for the request to be
/// withdrawn (or 10 s), and which records what it is told.
#[derive(Default)]
struct Waiter {
    errors: Mutex<Vec<String>>,
    updates: Mutex<Vec<SessionUpdate>>,
    withdrawn: Mutex<Vec<bool>>,
    panic_on_update: bool,
}

impl Client for Waiter {
    fn session_update(&self, notification: SessionNotification) {
        if self.panic_on_update {
            panic!("the app failed");
        }
        self.updates.lock().unwrap().push(notification.update);
    }

    fn request_permission(
        &self,
        cx: &RequestContext,
        _request: RequestPermissionRequest,
    ) -> Result<RequestPermissionResponse, RpcError> {
        let withdrawn = cx.wait_cancelled(Duration::from_secs(10));
        self.withdrawn.lock().unwrap().push(withdrawn);
        Ok(RequestPermissionResponse::cancelled())
    }

    fn ext_method(
        &self,
        _cx: &RequestContext,
        method: &str,
        _params: serde_json::Value,
    ) -> Result<serde_json::Value, RpcError> {
        if method == "_boom" {
            panic!("the handler failed");
        }
        Err(RpcError::method_not_found(method))
    }

    fn protocol_error(&self, error: &ProtocolError) {
        self.errors.lock().unwrap().push(error.to_string());
    }
}

fn run(transcript: &str, client: Arc<Waiter>, options: ConnectionOptions) -> Connection {
    let transcript = Transcript::parse(transcript).unwrap();
    let (agent, replay) = connect_with(
        transcript,
        client,
        ReplayOptions::default().connection(options),
    )
    .unwrap();
    agent
        .initialize(InitializeRequest::new(
            ClientCapabilities::none(),
            support::client_info(),
        ))
        .unwrap();
    replay.finish().unwrap();
    agent
}

const INIT: &str = r#"{"client": {"id": 0, "method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
"#;

fn wait_for(what: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !what() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_oversized_request_is_answered_and_the_stream_goes_on() {
    let big = "x".repeat(300);
    let transcript = format!(
        r#"{INIT}{{"agent": {{"jsonrpc": "2.0", "id": "big", "method": "_ext", "params": {{"pad": "{big}"}}}}}}
{{"client": {{"id": "big", "error": {{"code": -32600}}}}}}
{{"agent": {{"jsonrpc": "2.0", "id": "small", "method": "_ext"}}}}
{{"client": {{"id": "small", "error": {{"code": -32601}}}}}}"#
    );
    let client = Arc::new(Waiter::default());
    run(
        &transcript,
        Arc::clone(&client),
        ConnectionOptions::default().max_message_bytes(256),
    );
    let errors = client.errors.lock().unwrap();
    assert!(
        errors.iter().any(|e| e.contains("over the limit of 256")),
        "{errors:?}"
    );
}

#[test]
fn an_oversized_answer_fails_its_call() {
    let big = "x".repeat(300);
    let transcript = format!(
        r#"{INIT}{{"client": {{"id": 1, "method": "session/new"}}}}
{{"agent": {{"jsonrpc": "2.0", "id": 1, "result": {{"sessionId": "{big}"}}}}}}"#
    );
    let transcript = Transcript::parse(&transcript).unwrap();
    let client = Arc::new(Waiter::default());
    let (agent, replay) = connect_with(
        transcript,
        Arc::clone(&client),
        ReplayOptions::default().connection(ConnectionOptions::default().max_message_bytes(256)),
    )
    .unwrap();
    agent
        .initialize(InitializeRequest::new(
            ClientCapabilities::none(),
            support::client_info(),
        ))
        .unwrap();
    let failed = agent.new_session(NewSessionRequest::new("/w")).unwrap_err();
    assert!(
        matches!(
            failed,
            Error::Protocol(ProtocolError::Oversized { limit: 256, .. })
        ),
        "{failed}"
    );
    replay.finish().unwrap();
}

#[test]
fn requests_past_the_limit_are_answered_busy() {
    let transcript = format!(
        r#"{INIT}{{"agent": {{"jsonrpc": "2.0", "id": 1, "method": "session/request_permission", "params": {{"sessionId": "s", "toolCall": {{"toolCallId": "c"}}, "options": []}}}}}}
{{"agent": {{"jsonrpc": "2.0", "id": 2, "method": "session/request_permission", "params": {{"sessionId": "s", "toolCall": {{"toolCallId": "c"}}, "options": []}}}}}}
{{"client": {{"id": 2, "error": {{"code": -32603, "message": "too many requests"}}}}}}
{{"agent": {{"jsonrpc": "2.0", "method": "$/cancel_request", "params": {{"requestId": 1}}}}}}
{{"client": {{"id": 1, "result": {{"outcome": {{"outcome": "cancelled"}}}}}}}}"#
    );
    let client = Arc::new(Waiter::default());
    run(
        &transcript,
        Arc::clone(&client),
        ConnectionOptions::default().max_concurrent_requests(1),
    );
    // The agent withdrew request 1, and its handler saw it.
    assert_eq!(*client.withdrawn.lock().unwrap(), [true]);
}

#[test]
fn a_duplicate_open_id_is_refused_and_the_first_kept() {
    let transcript = format!(
        r#"{INIT}{{"agent": {{"jsonrpc": "2.0", "id": 7, "method": "session/request_permission", "params": {{"sessionId": "s", "toolCall": {{"toolCallId": "c"}}, "options": []}}}}}}
{{"agent": {{"jsonrpc": "2.0", "id": 7, "method": "session/request_permission", "params": {{"sessionId": "s", "toolCall": {{"toolCallId": "d"}}, "options": []}}}}}}
{{"client": {{"id": 7, "error": {{"code": -32600}}}}}}
{{"agent": {{"jsonrpc": "2.0", "method": "$/cancel_request", "params": {{"requestId": 7}}}}}}
{{"client": {{"id": 7, "result": {{"outcome": {{"outcome": "cancelled"}}}}}}}}"#
    );
    let client = Arc::new(Waiter::default());
    run(
        &transcript,
        Arc::clone(&client),
        ConnectionOptions::default(),
    );
    let errors = client.errors.lock().unwrap();
    assert!(
        errors.iter().any(|e| e.contains("reused the id")),
        "{errors:?}"
    );
}

#[test]
fn panics_in_the_client_are_contained() {
    let transcript = format!(
        r#"{INIT}{{"agent": {{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "s", "update": {{"sessionUpdate": "plan", "entries": []}}}}}}}}
{{"agent": {{"jsonrpc": "2.0", "id": 3, "method": "_boom"}}}}
{{"client": {{"id": 3, "error": {{"code": -32603}}}}}}
{{"agent": {{"jsonrpc": "2.0", "id": 4, "method": "_other"}}}}
{{"client": {{"id": 4, "error": {{"code": -32601}}}}}}"#
    );
    let client = Arc::new(Waiter {
        panic_on_update: true,
        ..Waiter::default()
    });
    let agent = run(
        &transcript,
        Arc::clone(&client),
        ConnectionOptions::default(),
    );
    // The stream went on after both panics: request 4 was answered. (The
    // fake agent closes its output once finished.)
    drop(agent);
    let errors = client.errors.lock().unwrap();
    assert!(
        errors.iter().any(|e| e.contains("session_update panicked")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("ext_method panicked")),
        "{errors:?}"
    );
}

#[test]
fn a_list_element_that_does_not_fit_is_skipped_alone() {
    let transcript = format!(
        r#"{INIT}{{"agent": {{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "s", "update": {{"sessionUpdate": "tool_call", "toolCallId": "c", "title": "Edit", "content": [{{"type": "diff", "path": "/w/a"}}, {{"type": "content", "content": {{"type": "text", "text": "kept"}}}}]}}}}}}}}
{{"quiet": 50}}"#
    );
    let client = Arc::new(Waiter::default());
    run(
        &transcript,
        Arc::clone(&client),
        ConnectionOptions::default(),
    );
    wait_for(|| !client.updates.lock().unwrap().is_empty());
    let updates = client.updates.lock().unwrap();
    let SessionUpdate::ToolCall(call) = &updates[0] else {
        panic!("{updates:?}")
    };
    assert_eq!(call.content.len(), 1);
    let errors = client.errors.lock().unwrap();
    assert!(
        errors
            .iter()
            .any(|e| e.contains("skipped /update/content/0")),
        "{errors:?}"
    );
}

/// Dropping a connection to an agent that will not exit does not wait for
/// it: a thread of its own ends it.
#[cfg(unix)]
#[test]
fn dropping_a_spawned_agent_does_not_block() {
    let mut command = std::process::Command::new("sh");
    command.arg("-c").arg("trap '' TERM; sleep 30");
    let agent = Connection::spawn_with(
        command,
        Arc::new(Waiter::default()),
        ConnectionOptions::default().shutdown_grace(Duration::from_millis(200)),
    )
    .unwrap();
    let pid = agent.pid().unwrap();
    let started = Instant::now();
    drop(agent);
    assert!(started.elapsed() < Duration::from_secs(1));
    // The reaper kills it after the grace.
    wait_for(|| {
        !std::path::Path::new(&format!("/proc/{pid}")).exists()
            || std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|stat| stat.contains(") Z"))
    });
}

/// An agent that sends and does not read: an answer larger than its pipe
/// waits to be written, and ending the agent does not wait for that.
#[cfg(unix)]
#[test]
fn ending_an_agent_that_does_not_read_is_bounded() {
    struct Big(Mutex<bool>);
    impl Client for Big {
        fn request_permission(
            &self,
            _: &RequestContext,
            _: RequestPermissionRequest,
        ) -> Result<RequestPermissionResponse, RpcError> {
            Ok(RequestPermissionResponse::cancelled())
        }
        fn ext_method(
            &self,
            _: &RequestContext,
            _: &str,
            _: serde_json::Value,
        ) -> Result<serde_json::Value, RpcError> {
            *self.0.lock().unwrap() = true;
            Ok("x".repeat(1 << 20).into())
        }
    }
    for by_drop in [false, true] {
        let mut command = std::process::Command::new("sh");
        command
            .arg("-c")
            .arg(r#"echo '{"jsonrpc": "2.0", "id": 9, "method": "_big"}'; exec sleep 30"#);
        let client = Arc::new(Big(Mutex::new(false)));
        let agent = Connection::spawn_with(
            command,
            client.clone(),
            ConnectionOptions::default().shutdown_grace(Duration::from_millis(100)),
        )
        .unwrap();
        wait_for(|| *client.0.lock().unwrap());
        // The answer fills the pipe a moment after the handler returns.
        thread::sleep(Duration::from_millis(200));
        let (done, ended) = std::sync::mpsc::channel();
        thread::spawn(move || {
            if by_drop {
                drop(agent);
            } else {
                let status = agent.shutdown(Duration::from_millis(100)).unwrap();
                assert!(status.is_some());
                // Nothing more is sent.
                let late = agent.notify("_late", &serde_json::json!({}));
                assert!(matches!(late, Err(Error::Closed | Error::Io(_))));
            }
            done.send(()).unwrap();
        });
        let bounded = ended.recv_timeout(Duration::from_secs(10));
        assert!(bounded.is_ok(), "by drop: {by_drop}");
    }
}

/// A standard-error line past the limit is cut and marked.
#[cfg(unix)]
#[test]
fn a_long_log_line_is_cut() {
    #[derive(Default)]
    struct Logs(Mutex<Vec<String>>);
    impl Client for Logs {
        fn request_permission(
            &self,
            _: &RequestContext,
            _: RequestPermissionRequest,
        ) -> Result<RequestPermissionResponse, RpcError> {
            Ok(RequestPermissionResponse::cancelled())
        }
        fn agent_log(&self, line: &str) {
            self.0.lock().unwrap().push(line.to_owned());
        }
    }
    let mut command = std::process::Command::new("sh");
    command
        .arg("-c")
        .arg("printf 'abcdefghijklmnop\\nok\\n' >&2");
    let logs = Arc::new(Logs::default());
    let agent = Connection::spawn_with(
        command,
        Arc::clone(&logs),
        ConnectionOptions::default().max_log_line_bytes(8),
    )
    .unwrap();
    agent.shutdown(Duration::from_secs(5)).unwrap();
    wait_for(|| logs.0.lock().unwrap().len() == 2);
    assert_eq!(*logs.0.lock().unwrap(), ["abcdefgh…", "ok"]);
}
