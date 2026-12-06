//! The client against recorded transcripts, replayed by a fake agent over
//! in-process pipes: no network, no agent installed.

mod support;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rich_acp::*;
use support::{Answer, Recorder, client_info, fixture, scratch, start};

fn init(connection: &Connection, capabilities: ClientCapabilities) -> InitializeResponse {
    connection
        .initialize(InitializeRequest::new(capabilities, client_info()))
        .unwrap()
}

#[test]
fn a_prompt_turn_streams_its_updates() {
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(&fixture("prompt_turn.jsonl"), None, Arc::clone(&recorder));

    let init = init(&agent, ClientCapabilities::none());
    assert_eq!(init.protocol_version, 1);
    assert!(init.agent_capabilities.load_session);
    assert!(init.agent_capabilities.prompt_capabilities.image);
    assert!(init.agent_capabilities.mcp_capabilities.http);
    assert_eq!(
        init.agent_info.as_ref().unwrap().display_name(),
        "Replay Agent"
    );
    assert!(
        agent
            .agent_capabilities()
            .unwrap()
            .session_capabilities
            .is_some()
    );

    let session = agent
        .new_session(NewSessionRequest::new("/home/user/project"))
        .unwrap();
    assert_eq!(session.session_id.as_str(), "sess_abc123def456");
    let modes = session.modes.unwrap();
    assert_eq!(modes.current_mode_id.as_str(), "ask");
    assert_eq!(
        modes.available_modes[1].description.as_deref(),
        Some("Writes code")
    );

    let prompt = PromptRequest {
        session_id: session.session_id.clone(),
        prompt: vec![
            ContentBlock::text("Can you analyze this code for potential issues?"),
            ContentBlock::Resource(EmbeddedResource {
                resource: ResourceContents::Text(TextResourceContents {
                    uri: "file:///home/user/project/main.py".into(),
                    text: "def process_data(items):\n    for item in items:\n        print(item)"
                        .into(),
                    mime_type: Some("text/x-python".into()),
                }),
                annotations: None,
            }),
        ],
    };
    let done = agent.prompt(prompt).unwrap();
    assert_eq!(done.stop_reason, StopReason::EndTurn);
    replay.finish();

    let updates = recorder.updates();
    let kinds: Vec<&str> = updates.iter().map(SessionUpdate::kind).collect();
    assert_eq!(
        kinds,
        [
            "available_commands_update",
            "plan",
            "agent_thought_chunk",
            "agent_message_chunk",
            "agent_message_chunk",
            "tool_call",
            "tool_call_update",
            "tool_call_update",
            "future_update_kind",
            "usage_update",
        ]
    );
    assert_eq!(
        recorder.message_text(),
        "I'll analyze your code for potential issues."
    );

    let SessionUpdate::AvailableCommandsUpdate(commands) = &updates[0] else {
        unreachable!()
    };
    assert_eq!(commands.available_commands[0].name, "web");
    let SessionUpdate::Plan(plan) = &updates[1] else {
        unreachable!()
    };
    assert_eq!(plan.entries.len(), 2);
    assert_eq!(plan.entries[0].priority, PlanEntryPriority::High);
    assert_eq!(plan.entries[1].status, PlanEntryStatus::Pending);
    let SessionUpdate::AgentMessageChunk(chunk) = &updates[3] else {
        unreachable!()
    };
    assert_eq!(chunk.message_id.as_deref(), Some("msg_agent_c42b9"));

    // The tool call, with its updates applied as an app would.
    let SessionUpdate::ToolCall(call) = &updates[5] else {
        unreachable!()
    };
    let mut call = call.clone();
    assert_eq!(call.kind, ToolKind::Other);
    assert_eq!(call.locations[0].line, Some(1));
    for update in &updates[6..8] {
        let SessionUpdate::ToolCallUpdate(update) = update else {
            unreachable!()
        };
        call.apply(update);
    }
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(call.title, "Analyzing Python code");
    assert_eq!(call.content.len(), 3);
    let ToolCallContent::Diff(diff) = &call.content[1] else {
        panic!("{:?}", call.content[1])
    };
    assert_eq!(diff.old_text.as_deref(), Some("print(item)"));
    assert_eq!(diff.new_text, "print(repr(item))");
    assert_eq!(call.content[2].kind(), "hologram");

    let SessionUpdate::Unknown { value, .. } = &updates[8] else {
        unreachable!()
    };
    assert_eq!(value["payload"][2], 3);
    let SessionUpdate::UsageUpdate(usage) = &updates[9] else {
        unreachable!()
    };
    assert_eq!((usage.used, usage.size), (53000, 200000));
    assert_eq!(usage.cost.as_ref().unwrap().currency, "USD");

    // The line that was not JSON was reported and skipped.
    let errors = recorder.errors.lock().unwrap();
    assert_eq!(errors.len(), 1, "{errors:?}");
}

#[test]
fn a_permission_request_is_answered() {
    let recorder = Arc::new(Recorder::new(Answer::Choose("allow-once")));
    let (agent, replay) = start(&fixture("permission.jsonl"), None, Arc::clone(&recorder));
    init(&agent, ClientCapabilities::none());
    let session = agent
        .new_session(NewSessionRequest::new("/home/user/project"))
        .unwrap();
    let done = agent
        .prompt(PromptRequest::text(session.session_id, "Fix the config"))
        .unwrap();
    assert_eq!(done.stop_reason, StopReason::EndTurn);
    replay.finish();

    let permissions = recorder.permissions.lock().unwrap();
    assert_eq!(permissions.len(), 1);
    let request = &permissions[0];
    assert_eq!(request.tool_call.kind, Some(ToolKind::Edit));
    assert_eq!(request.options.len(), 3);
    assert!(request.options[1].kind.allows());
    assert!(!request.options[2].kind.allows());
    assert_eq!(
        request
            .option(&PermissionOptionKind::RejectOnce)
            .unwrap()
            .option_id
            .as_str(),
        "reject-once"
    );
}

#[test]
fn file_reads_and_writes_stay_in_the_workspace() {
    let dir = scratch("files");
    std::fs::write(dir.join("notes.txt"), "first\nsecond\nthird\n").unwrap();
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")).in_workspace(&dir));
    let (agent, replay) = start(&fixture("files.jsonl"), Some(&dir), Arc::clone(&recorder));
    let capabilities = ClientCapabilities::none()
        .read_files(true)
        .write_files(true);
    init(&agent, capabilities.clone());
    assert_eq!(agent.client_capabilities(), capabilities);
    let session = agent.new_session(NewSessionRequest::new(&dir)).unwrap();
    let done = agent
        .prompt(PromptRequest::text(session.session_id, "Edit"))
        .unwrap();
    assert_eq!(done.stop_reason, StopReason::EndTurn);
    replay.finish();
    assert_eq!(
        std::fs::read_to_string(dir.join("out/new.txt")).unwrap(),
        "{\n  \"debug\": true\n}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn capabilities_not_offered_are_refused() {
    let recorder =
        Arc::new(Recorder::new(Answer::Choose("unused")).in_workspace(&scratch("refused")));
    let (agent, replay) = start(&fixture("refused.jsonl"), None, Arc::clone(&recorder));
    init(&agent, ClientCapabilities::none());
    replay.finish();
}

#[test]
fn cancelling_answers_the_open_permission_request() {
    let recorder = Arc::new(Recorder::new(Answer::BlockThen("allow")));
    let asked = recorder.on_ask();
    let (agent, replay) = start(&fixture("cancel.jsonl"), None, Arc::clone(&recorder));
    let agent = Arc::new(agent);
    init(&agent, ClientCapabilities::none());
    let session = agent
        .new_session(NewSessionRequest::new("/home/user/project"))
        .unwrap();
    let id = session.session_id.clone();

    let turn = agent
        .start_prompt(PromptRequest::text(id.clone(), "Run the tests"))
        .unwrap();
    // The user cancels while the permission prompt is open.
    asked.recv_timeout(Duration::from_secs(10)).unwrap();
    let canceller = Arc::clone(&agent);
    thread::spawn(move || canceller.cancel(&id).unwrap())
        .join()
        .unwrap();

    let done = turn.wait().unwrap();
    assert_eq!(done.stop_reason, StopReason::Cancelled);
    // The prompt closes late; its answer must not reach the agent (the
    // transcript ends with a quiet period).
    recorder.release();
    replay.finish();
    let updates = recorder.updates();
    let SessionUpdate::ToolCallUpdate(update) = updates.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(update.status, Some(ToolCallStatus::Failed));
}

#[test]
fn errors_from_the_agent() {
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(&fixture("errors.jsonl"), None, Arc::clone(&recorder));
    let init = init(&agent, ClientCapabilities::none());
    assert_eq!(init.auth_methods.len(), 2);
    assert!(init.auth_methods[1].in_terminal());

    let refused = agent.new_session(NewSessionRequest::new("/w")).unwrap_err();
    let Error::Rpc(rpc) = &refused else {
        panic!("{refused}")
    };
    assert!(rpc.is_auth_required());
    agent.authenticate("api-key").unwrap();
    let session = agent.new_session(NewSessionRequest::new("/w")).unwrap();

    let failed = agent
        .prompt(PromptRequest::text(session.session_id, "Hi"))
        .unwrap_err();
    let Error::Rpc(rpc) = &failed else {
        panic!("{failed}")
    };
    assert_eq!(rpc.code, RpcError::INTERNAL_ERROR);
    assert_eq!(rpc.data.as_ref().unwrap()["details"], "model overloaded");
    assert!(failed.to_string().contains("Internal error"));
    replay.finish();

    // The transcript is over: the agent closed its end.
    let errors = recorder.errors.lock().unwrap();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("unknown request"), "{errors:?}");
    drop(errors);
    for _ in 0..200 {
        if agent.is_closed() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(agent.is_closed());
    assert!(matches!(
        agent.new_session(NewSessionRequest::new("/w")),
        Err(Error::Closed)
    ));
}

#[test]
fn a_loaded_session_replays_its_history_before_the_answer() {
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(&fixture("load.jsonl"), None, Arc::clone(&recorder));
    let init = init(&agent, ClientCapabilities::none());
    assert!(init.agent_capabilities.load_session);
    let loaded = agent
        .load_session(LoadSessionRequest {
            session_id: "sess_kept".into(),
            cwd: "/w".into(),
            mcp_servers: Vec::new(),
        })
        .unwrap();
    assert_eq!(loaded.modes.unwrap().current_mode_id.as_str(), "ask");
    // Every update of the history has been handed over by the time
    // `load_session` returns.
    let updates = recorder.updates();
    assert_eq!(updates.len(), 2, "{updates:?}");
    assert!(matches!(&updates[0], SessionUpdate::UserMessageChunk(c)
        if c.content.as_text() == Some("Earlier question")));
    assert_eq!(recorder.message_text(), "Earlier answer.");
    let gone = agent
        .load_session(LoadSessionRequest {
            session_id: "sess_gone".into(),
            cwd: "/w".into(),
            mcp_servers: Vec::new(),
        })
        .unwrap_err();
    assert!(
        matches!(&gone, Error::Rpc(e) if e.code == RpcError::RESOURCE_NOT_FOUND),
        "{gone}"
    );
    replay.finish();
}

#[test]
fn a_session_is_not_loaded_from_an_agent_that_cannot() {
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    // The transcript expects nothing after `initialize`: the call is
    // refused before it is sent.
    let transcript = r#"{"client": {"id": 0, "method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
{"quiet": 100}"#;
    let (agent, replay) = start(transcript, None, Arc::clone(&recorder));
    assert!(
        !init(&agent, ClientCapabilities::none())
            .agent_capabilities
            .load_session
    );
    let refused = agent
        .load_session(LoadSessionRequest {
            session_id: "sess".into(),
            cwd: "/w".into(),
            mcp_servers: Vec::new(),
        })
        .unwrap_err();
    assert!(
        matches!(&refused, Error::Rpc(e) if e.code == RpcError::METHOD_NOT_FOUND),
        "{refused}"
    );
    replay.finish();
}

#[test]
fn an_unsupported_version_is_refused() {
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(&fixture("version.jsonl"), None, recorder);
    let error = agent
        .initialize(InitializeRequest::new(
            ClientCapabilities::none(),
            client_info(),
        ))
        .unwrap_err();
    assert!(
        matches!(
            &error,
            Error::UnsupportedVersion {
                offered: 1,
                answered: 2,
                supported,
                ..
            } if *supported == SUPPORTED_PROTOCOL_VERSIONS
        ),
        "{error}"
    );
    replay.finish();
}

#[cfg(unix)]
#[test]
fn terminals_run_inside_the_workspace() {
    let dir = scratch("terminal");
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")).in_workspace(&dir));
    let (agent, replay) = start(
        &fixture("terminal.jsonl"),
        Some(&dir),
        Arc::clone(&recorder),
    );
    init(&agent, ClientCapabilities::none().terminals(true));
    replay.finish();
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn terminal_output_holds_both_streams() {
    let dir = scratch("terminal-output");
    let terminals = Terminals::new(Workspace::new(&dir).unwrap(), TerminalOptions::default());
    let created = terminals
        .create(
            &CreateTerminalRequest::new("s", "sh")
                .args(["-c", "printf 'hello '; printf 'world' >&2; echo $ACP_TEST"])
                .env(vec![EnvVariable::new("ACP_TEST", "set")]),
        )
        .unwrap();
    let request = TerminalRequest::new("s", created.terminal_id);
    let cx = RequestContext::new(1, "terminal/wait_for_exit");
    let exit = terminals.wait_for_exit(&request, &cx).unwrap();
    assert_eq!(exit.exit_code, Some(0));
    let output = terminals.output(&request).unwrap();
    for part in ["hello", "world", "set"] {
        assert!(output.output.contains(part), "{:?}", output.output);
    }
    terminals.release(&request).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// A real child process on stdio: a shell script that answers
/// `initialize` and writes a log line to standard error.
#[cfg(unix)]
#[test]
fn a_spawned_agent_speaks_on_stdio() {
    let script = r#"read line
echo "starting up" >&2
printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1,"agentInfo":{"name":"sh-agent","version":"0.1"}}}'
read rest || exit 0"#;
    let mut command = std::process::Command::new("sh");
    command.arg("-c").arg(script);
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let agent = Connection::spawn(command, Arc::clone(&recorder)).unwrap();
    let init = init(&agent, ClientCapabilities::none());
    assert_eq!(init.agent_info.unwrap().name, "sh-agent");
    let status = agent.shutdown(Duration::from_secs(5)).unwrap().unwrap();
    assert!(status.success());
    for _ in 0..200 {
        if !recorder.logs.lock().unwrap().is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*recorder.logs.lock().unwrap(), ["starting up"]);
}

#[test]
fn a_turn_recorded_from_a_real_agent_replays() {
    // tests/fixtures/claude_agent.jsonl was recorded from the Claude Agent
    // ACP adapter with examples/agent.rs, then trimmed (see its note).
    let dir = scratch("claude_agent");
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")).in_workspace(&dir));
    let (agent, replay) = start(
        &fixture("claude_agent.jsonl"),
        Some(&dir),
        Arc::clone(&recorder),
    );
    let init = init(&agent, ClientCapabilities::none());
    assert_eq!(init.protocol_version, 1);
    assert_eq!(
        init.agent_info.as_ref().unwrap().display_name(),
        "Claude Agent"
    );
    assert!(init.agent_capabilities.load_session);

    let session = agent.new_session(NewSessionRequest::new(&dir)).unwrap();
    assert_eq!(session.modes.unwrap().current_mode_id.as_str(), "default");
    let done = agent
        .prompt(PromptRequest::text(
            session.session_id,
            "Reply with the single word: pong",
        ))
        .unwrap();
    assert_eq!(done.stop_reason, StopReason::EndTurn);
    replay.finish();

    let updates = recorder.updates();
    let kinds: Vec<&str> = updates.iter().map(SessionUpdate::kind).collect();
    assert_eq!(
        kinds,
        [
            "available_commands_update",
            "available_commands_update",
            "session_info_update",
            "usage_update",
            "agent_message_chunk",
            "usage_update",
            "usage_update",
        ]
    );
    assert_eq!(recorder.message_text(), "pong");
    let _ = std::fs::remove_dir_all(dir);
}

/// The agent exits mid-turn: the waiting prompt wakes with `Closed`, and
/// the client hears once, after the last update, that the agent is gone.
#[test]
fn a_disconnection_is_told_once_after_the_last_update() {
    let transcript = r#"{"client": {"id": 0, "method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
{"client": {"id": 1, "method": "session/prompt"}}
{"agent": {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Half"}}}}}
{"close": "output"}"#;
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(transcript, None, Arc::clone(&recorder));
    init(&agent, ClientCapabilities::none());
    let turn = agent.prompt(PromptRequest::text(SessionId::from("s"), "Go"));
    assert!(matches!(turn, Err(Error::Closed)), "{turn:?}");
    replay.finish();
    for _ in 0..200 {
        if !recorder.disconnects.lock().unwrap().is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*recorder.disconnects.lock().unwrap(), [1]);
    assert!(agent.is_closed());
    // Over streams there is no process to have exited.
    assert_eq!(agent.exit_status(Duration::ZERO), None);
}

/// A control call is bounded when asked; a prompt never is.
#[test]
fn a_control_call_times_out_but_a_prompt_waits() {
    let transcript = r#"{"client": {"id": 0, "method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
{"client": {"id": 1, "method": "session/new"}}
{"client": {"id": 2, "method": "session/prompt"}}
{"quiet": 300}
{"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}
{"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "late"}}}"#;
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(transcript, None, Arc::clone(&recorder));
    init(&agent, ClientCapabilities::none());
    agent.set_control_timeout(Some(Duration::from_millis(50)));
    let new = agent.new_session(NewSessionRequest::new("/w"));
    assert!(matches!(new, Err(Error::Timeout)), "{new:?}");
    // Longer than the control timeout: the turn still ends as the agent
    // says.
    let done = agent
        .prompt(PromptRequest::text(SessionId::from("s"), "Go"))
        .unwrap();
    assert_eq!(done.stop_reason, StopReason::EndTurn);
    replay.finish();
    // The late answer to `session/new` had no one waiting.
    for _ in 0..200 {
        if !recorder.errors.lock().unwrap().is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let errors = recorder.errors.lock().unwrap();
    assert!(
        errors.iter().any(|e| e.contains("no longer waited for")),
        "{errors:?}"
    );
}

/// An agent that stops reading: cancelling fails, and says so, rather
/// than seeming to have been sent.
#[test]
fn cancelling_an_agent_that_stopped_reading_fails() {
    let transcript = r#"{"client": {"id": 0, "method": "initialize"}}
{"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
{"close": "input"}
{"quiet": 100}"#;
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let (agent, replay) = start(transcript, None, Arc::clone(&recorder));
    init(&agent, ClientCapabilities::none());
    // The step that closes the input runs right after `initialize`'s
    // answer; give it a moment. A cancel sent before it closes is written
    // but never read, so the agent sees nothing either way.
    let mut sent = Ok(());
    for _ in 0..200 {
        sent = agent.cancel(&SessionId::from("s"));
        if sent.is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(sent, Err(Error::Io(_))), "{sent:?}");
    replay.finish();
}

/// A spawned agent that exits: how it ended is there to be told.
#[cfg(unix)]
#[test]
fn a_spawned_agent_that_exits_says_how() {
    let mut command = std::process::Command::new("sh");
    command.arg("-c").arg("exit 3");
    let recorder = Arc::new(Recorder::new(Answer::Choose("unused")));
    let agent = Connection::spawn(command, Arc::clone(&recorder)).unwrap();
    let status = agent.exit_status(Duration::from_secs(10)).unwrap();
    assert_eq!(status.code(), Some(3));
    for _ in 0..200 {
        if !recorder.disconnects.lock().unwrap().is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*recorder.disconnects.lock().unwrap(), [0]);
}

/// Every recorded fixture is format 1 and must replay in every 1.x
/// release (docs/formats/acp-transcript.md); here, that each still parses.
#[test]
fn every_fixture_parses_strictly() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            rich_acp::replay::Transcript::read(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            count += 1;
        }
    }
    assert_eq!(count, 10);
}

#[test]
fn transcripts_are_strict() {
    use rich_acp::replay::{ReplayErrorKind, Transcript};
    let unknown = Transcript::parse("{\"note\": \"x\"}\n{\"pause\": 5}").unwrap_err();
    assert_eq!(unknown.kind, ReplayErrorKind::UnknownStep);
    assert_eq!(unknown.step.map(|s| s.get()), Some(2));
    assert!(
        unknown.to_string().contains("newer rs-rich-acp"),
        "{unknown}"
    );
    let newer = Transcript::parse("{\"transcript\": 2}\n{\"note\": \"x\"}").unwrap_err();
    assert_eq!(newer.kind, ReplayErrorKind::UnsupportedVersion);
    let named = Transcript::parse("{\"transcript\": 1}\n{\"note\": \"x\"}").unwrap();
    assert_eq!(named.len(), 1);
    let shape = Transcript::parse("{\"quiet\": \"long\"}").unwrap_err();
    assert_eq!(shape.kind, ReplayErrorKind::Malformed);
    let two = Transcript::parse("{\"note\": \"x\", \"raw\": \"y\"}").unwrap_err();
    assert_eq!(two.kind, ReplayErrorKind::Malformed);
}
