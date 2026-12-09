//! A client for the [Agent Client Protocol](https://agentclientprotocol.com)
//! (ACP), version 1: drive a coding agent (Claude Code through its ACP
//! adapter, Gemini CLI, Codex, …) over JSON-RPC 2.0 on its standard input
//! and output.
//!
//! This crate is an rs-rich addition, not a port: Python `rich` has no
//! agents. It is Cornacai's protocol layer
//! ([the design note](https://buchochelliq-labs.github.io/rs-rich-cli/design/cornacai/)),
//! written clean-room from the public specification, and it has no terminal
//! code: the app draws, prompts and decides.
//!
//! - [`Connection`] starts the agent ([`Connection::spawn`]) or runs over
//!   any streams ([`Connection::from_streams`]), and makes the client's
//!   calls: [`initialize`](Connection::initialize),
//!   [`new_session`](Connection::new_session),
//!   [`prompt`](Connection::prompt), [`cancel`](Connection::cancel), ….
//! - The app implements [`Client`] to answer the agent: streamed
//!   [`SessionUpdate`]s, permission requests, and the file and terminal
//!   methods, each with the request's [`RequestContext`].
//! - Capabilities are opt-in: [`ClientCapabilities::default`] offers
//!   nothing, and the connection refuses a file or terminal request the
//!   client did not offer before the client sees it.
//! - [`Workspace`], [`fs`] and [`Terminals`] answer those requests inside
//!   the session's root set, if the app wants them.
//! - [`replay`] is a fake agent that replays a recorded transcript, for
//!   testing a client (or showing an app) with no agent installed.
//!
//! Threads, no async runtime: one reader thread per connection, and a
//! thread per request from the agent, so a handler may block on the user.
//!
//! ```
//! use rich_acp::replay::{Transcript, connect};
//! use rich_acp::*;
//!
//! struct App;
//!
//! impl Client for App {
//!     fn session_update(&self, notification: SessionNotification) {
//!         if let SessionUpdate::AgentMessageChunk(chunk) = notification.update {
//!             print!("{}", chunk.content.as_text().unwrap_or(""));
//!         }
//!     }
//!
//!     fn request_permission(
//!         &self,
//!         _cx: &RequestContext,
//!         request: RequestPermissionRequest,
//!     ) -> Result<RequestPermissionResponse, RpcError> {
//!         // A real client asks the user. This one refuses.
//!         Ok(match request.option(&PermissionOptionKind::RejectOnce) {
//!             Some(option) => RequestPermissionResponse::selected(option.option_id.clone()),
//!             None => RequestPermissionResponse::cancelled(),
//!         })
//!     }
//! }
//!
//! // A real agent: `Connection::spawn(Command::new("my-agent"), App)?`.
//! // Here, a recorded one.
//! let (agent, replay) = connect(
//!     Transcript::parse(
//!         r#"{"client": {"method": "initialize"}}
//! {"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
//! {"client": {"method": "session/new"}}
//! {"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s1"}}}
//! {"client": {"method": "session/prompt", "params": {"prompt": [{"type": "text", "text": "Hello!"}]}}}
//! {"agent": {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi."}}}}}
//! {"agent": {"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}}}"#,
//!     )?,
//!     App,
//! )?;
//! agent.initialize(InitializeRequest::new(
//!     ClientCapabilities::none(),
//!     Implementation::new("example", "0.1.0"),
//! ))?;
//! let session = agent.new_session(NewSessionRequest::new("/home/me/project"))?;
//! let done = agent.prompt(PromptRequest::text(session.session_id, "Hello!"))?;
//! println!("\n({})", done.stop_reason);
//! replay.finish()?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Stability
//!
//! - **The protocol.** rs-rich-acp 1.x speaks ACP protocol version 1
//!   ([`SUPPORTED_PROTOCOL_VERSIONS`]). A 1.x minor release may add version
//!   2 beside it, in a module of its own, and widen the range; a version 2
//!   that cannot live beside version 1 is rs-rich-acp 2.0.
//! - **The messages** follow the ACP schema at [`SCHEMA_VERSION`]. A minor
//!   release follows the schema's additive changes within version 1: new
//!   fields, variants, methods and capabilities, which `#[non_exhaustive]`
//!   makes additive here. A stable field the spec renames or removes is
//!   read both ways (an `Option`), not a major release. A kind that
//!   arrives as `Unknown` may become a named variant in a minor release:
//!   match on its `kind()` and read the raw value with
//!   `serde_json::to_value`, which works before and after.
//! - **Forward compatibility.** Unknown fields are ignored, as the spec
//!   requires; unknown variants and enum strings are kept as `Unknown`; a
//!   list element that does not fit its type is skipped alone and reported
//!   ([`ProtocolError::Skipped`]); unknown requests reach
//!   [`Client::ext_method`], unknown notifications
//!   [`Client::ext_notification`]. An agent answering a newer protocol
//!   version is refused.
//! - **The `unstable` feature** is reserved for spec-unstable parts of ACP,
//!   typed: outside SemVer, they may change or go in any release. At
//!   schema 1.15.0 it adds nothing: every item typed here is in the stable
//!   schema, and the unstable parts an agent sends (session listing,
//!   configuration options, …) stay raw `Value`s.
//! - **Dependencies.** `serde` 1 and `serde_json` 1 are the protocol here
//!   and public (`Serialize`/`Deserialize` on every message,
//!   `serde_json::Value` for free-form fields and extensions,
//!   `serde_json::Error` in [`Error::Json`]): a major of either is a major
//!   of rs-rich-acp. `serde_json` is taken without `preserve_order`, so
//!   depending on this crate changes no other code's `Map` order.
//! - **Transcripts** ([`replay`]) are a written format
//!   ([`docs/formats/acp-transcript.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/acp-transcript/)), strict, and the recorded fixtures
//!   replay in every 1.x release.
//! - **Threads.** [`Connection`], [`Terminals`], [`Workspace`], the
//!   errors and every message type are `Send` and `Sync`; [`Pending`] is
//!   `Send` only, and consumed by its `wait`. [`Client`]'s `Send + Sync +
//!   'static` supertraits are a promise.
//!
//! # Limits
//!
//! What the agent sends is bounded, and nothing it sends makes the
//! connection panic: [`ConnectionOptions`] (64 MiB a message, 64 KiB a log
//! line, 64 requests handled at once), [`fs::FsOptions`] (16 MiB a read)
//! and [`TerminalOptions`] (32 terminals, 16 MiB of output each). A prompt
//! is not bounded in time, as a turn may be long: for an agent that hangs,
//! [`cancel`](Connection::cancel), wait, then
//! [`shutdown`](Connection::shutdown).
//!
//! # What this crate enforces
//!
//! **Enforced here, whatever the [`Client`] does** (a 1.x guarantee):
//!
//! - the capability gate: `fs/*` and `terminal/*` requests not offered in
//!   `initialize` are answered "method not found" before the client sees
//!   them;
//! - [`Connection::cancel`] answers the session's open permission requests
//!   `cancelled` and drops the app's late answer;
//! - `session/load` is not sent to an agent that did not advertise it;
//! - a handler not written answers "method not found";
//! - the bounds under [Limits](#limits).
//!
//! **Helpers the app chooses to call:** [`Workspace::check`], the [`fs`]
//! helpers, [`Terminals`], and [`controls_execution`], which is advisory: a
//! predicate, not a gate.
//!
//! **The app's alone:** what a permission prompt shows, and its answer;
//! reviewing writes (with [`fs::write_text_file_if`] against what was
//! reviewed); which commands may run; which environment the agent and its
//! commands see (the agent's is the spawning `Command`'s; a command's is
//! the client's plus the agent's variables); whether they keep the
//! controlling terminal ([`ConnectionOptions::detach`],
//! [`TerminalOptions::detach`]: off by default); and that
//! `session/request_permission` is advisory in ACP: an agent runs
//! unsandboxed, with the user's rights, and can run its own tools without
//! asking. The agent's text in every typed field is untrusted: sanitise it
//! before it reaches a terminal (this crate's error `Display`s already
//! show control characters visibly).

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod client;
mod connection;
mod detach;
mod error;
pub mod fs;
pub mod replay;
mod schema;
mod terminals;
mod workspace;

pub use client::{Client, RequestContext};
pub use connection::{Connection, ConnectionOptions, Pending};
pub use error::{Error, ProtocolError, RpcError};
pub use schema::*;
pub use terminals::{DEFAULT_OUTPUT_LIMIT, TerminalOptions, Terminals};
pub use workspace::{Workspace, controls_execution};

/// The README's examples, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
