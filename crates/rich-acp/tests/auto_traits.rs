//! `Send` and `Sync` of rs-rich-acp's public types, asserted at compile
//! time (#960 item 20), as the other crates' are. Losing either on a type
//! listed here is a breaking change, so it fails this test's build rather
//! than passing unnoticed. `Pending<R>` is `Send` and not `Sync`: it holds
//! a channel's receiving end and is consumed by `wait`.

#![allow(dead_code)]

use rich_acp::fs::{FsOptions, WriteError};
use rich_acp::replay::{FakeAgent, ReplayError, ReplayErrorKind, ReplayOptions, Transcript};
use rich_acp::*;

fn send_sync<T: Send + Sync>() {}
fn send<T: Send>() {}

#[test]
fn the_connection_and_helpers_are_send_and_sync() {
    send_sync::<Connection>();
    send_sync::<ConnectionOptions>();
    send_sync::<RequestContext>();
    send_sync::<Terminals>();
    send_sync::<TerminalOptions>();
    send_sync::<Workspace>();
    send_sync::<FsOptions>();
    send_sync::<FakeAgent>();
    send_sync::<Transcript>();
    send_sync::<ReplayOptions>();
    send::<Pending<PromptResponse>>();
}

#[test]
fn errors_are_send_and_sync() {
    send_sync::<Error>();
    send_sync::<RpcError>();
    send_sync::<ProtocolError>();
    send_sync::<WriteError>();
    send_sync::<ReplayError>();
    send_sync::<ReplayErrorKind>();
}

#[test]
fn messages_are_send_and_sync() {
    send_sync::<InitializeRequest>();
    send_sync::<InitializeResponse>();
    send_sync::<ClientCapabilities>();
    send_sync::<AgentCapabilities>();
    send_sync::<AuthMethod>();
    send_sync::<AuthenticateResponse>();
    send_sync::<McpServer>();
    send_sync::<NewSessionRequest>();
    send_sync::<NewSessionResponse>();
    send_sync::<LoadSessionRequest>();
    send_sync::<SetSessionModeResponse>();
    send_sync::<PromptRequest>();
    send_sync::<PromptResponse>();
    send_sync::<SessionNotification>();
    send_sync::<SessionUpdate>();
    send_sync::<ContentBlock>();
    send_sync::<ToolCall>();
    send_sync::<ToolCallUpdate>();
    send_sync::<ToolCallContent>();
    send_sync::<RequestPermissionRequest>();
    send_sync::<RequestPermissionResponse>();
    send_sync::<ReadTextFileRequest>();
    send_sync::<WriteTextFileRequest>();
    send_sync::<CreateTerminalRequest>();
    send_sync::<TerminalOutputResponse>();
    send_sync::<KillTerminalResponse>();
    send_sync::<ReleaseTerminalResponse>();
    send_sync::<TerminalExitStatus>();
}

/// A client behind a pointer is a client: `Arc<dyn Client>` and `Box<C>`.
#[test]
fn clients_behind_pointers_are_clients() {
    fn client<C: Client>() {}
    client::<std::sync::Arc<dyn Client>>();
    client::<Box<dyn Client>>();
}
