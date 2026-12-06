//! [`Client`]: what the app implements to answer the agent, and the
//! [`RequestContext`] each of its handlers is given.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::{ProtocolError, RpcError};
use crate::schema::{
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalResponse, ReadTextFileRequest,
    ReadTextFileResponse, ReleaseTerminalResponse, RequestPermissionRequest,
    RequestPermissionResponse, SessionNotification, TerminalExitStatus, TerminalOutputResponse,
    TerminalRequest, WriteTextFileRequest, WriteTextFileResponse,
};

/// The client side of a connection: the app's answers to the agent.
///
/// Implemented by apps; the connection calls it. Its `Send + Sync +
/// 'static` supertraits are a promise: a handler runs on a thread of the
/// connection's.
///
/// [`session_update`](Client::session_update) is called on the
/// connection's reader thread, in the order the notifications arrive, so it
/// should hand the update to the app's own loop and return. Every request
/// from the agent runs on a thread of its own, so a handler may block (on
/// the user, for a permission prompt, or on a command, for
/// `terminal/wait_for_exit`) without holding up the stream. Each handler is
/// given the request's [`RequestContext`]: its id, and whether the agent has
/// withdrawn it (`$/cancel_request`).
///
/// Only [`request_permission`](Client::request_permission) must be
/// written. The file and terminal handlers answer "method not found" until
/// they are, and the connection refuses them anyway unless the matching
/// capability was offered in `initialize`
/// ([`ClientCapabilities`](crate::ClientCapabilities)).
///
/// A panic in any of these is caught: on the reader thread the connection
/// reports it ([`ProtocolError::ClientPanicked`]) and carries on; in a
/// handler's thread the request is answered "internal error".
///
/// # How the trait grows
///
/// A spec method this release does not type reaches
/// [`ext_method`](Client::ext_method) or
/// [`ext_notification`](Client::ext_notification). When a minor release
/// types one, the new handler's default body forwards to `ext_method` (a
/// new notification hook's to `ext_notification`) with the raw
/// parameters, so a client that already answered it there sees no change
/// until it overrides the new method.
///
/// ```
/// use rich_acp::replay::{Transcript, connect};
/// use rich_acp::*;
///
/// /// Refuses every permission request, and prints the agent's answer.
/// struct App;
///
/// impl Client for App {
///     fn session_update(&self, notification: SessionNotification) {
///         if let SessionUpdate::AgentMessageChunk(chunk) = notification.update {
///             print!("{}", chunk.content.as_text().unwrap_or(""));
///         }
///     }
///
///     fn request_permission(
///         &self,
///         _cx: &RequestContext,
///         request: RequestPermissionRequest,
///     ) -> Result<RequestPermissionResponse, RpcError> {
///         Ok(match request.option(&PermissionOptionKind::RejectOnce) {
///             Some(option) => RequestPermissionResponse::selected(option.option_id.clone()),
///             None => RequestPermissionResponse::cancelled(),
///         })
///     }
/// }
///
/// let transcript = Transcript::parse(
///     r#"{"client": {"method": "initialize"}}
/// {"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1}}}
/// {"agent": {"jsonrpc": "2.0", "id": "p", "method": "session/request_permission", "params": {"sessionId": "s", "toolCall": {"toolCallId": "c"}, "options": [{"optionId": "no", "name": "No", "kind": "reject_once"}]}}}
/// {"client": {"id": "p", "result": {"outcome": {"outcome": "selected", "optionId": "no"}}}}"#,
/// )?;
/// let (agent, replay) = connect(transcript, App)?;
/// agent.initialize(InitializeRequest::new(
///     ClientCapabilities::none(),
///     Implementation::new("doc", "0.0.0"),
/// ))?;
/// replay.finish()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Client: Send + Sync + 'static {
    /// A `session/update` notification: a message chunk, a tool call or its
    /// update, a plan, …. The agent's text in it is untrusted: sanitise it
    /// before it reaches a terminal.
    fn session_update(&self, notification: SessionNotification) {
        let _ = notification;
    }

    /// `session/request_permission`: ask the user. If the app cancels the
    /// turn with [`Connection::cancel`](crate::Connection::cancel) while
    /// this is waiting, the connection answers `cancelled` itself, marks
    /// `cx` cancelled, and drops this handler's answer.
    fn request_permission(
        &self,
        cx: &RequestContext,
        request: RequestPermissionRequest,
    ) -> Result<RequestPermissionResponse, RpcError>;

    /// `fs/read_text_file` (needs `fs.readTextFile`). See
    /// [`fs::read_text_file`](crate::fs::read_text_file).
    fn read_text_file(
        &self,
        cx: &RequestContext,
        request: ReadTextFileRequest,
    ) -> Result<ReadTextFileResponse, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("fs/read_text_file"))
    }

    /// `fs/write_text_file` (needs `fs.writeTextFile`). See
    /// [`fs::write_text_file`](crate::fs::write_text_file).
    fn write_text_file(
        &self,
        cx: &RequestContext,
        request: WriteTextFileRequest,
    ) -> Result<WriteTextFileResponse, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("fs/write_text_file"))
    }

    /// `terminal/create` (needs `terminal`). See
    /// [`Terminals`](crate::Terminals).
    fn create_terminal(
        &self,
        cx: &RequestContext,
        request: CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("terminal/create"))
    }

    /// `terminal/output`.
    fn terminal_output(
        &self,
        cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<TerminalOutputResponse, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("terminal/output"))
    }

    /// `terminal/wait_for_exit`.
    fn wait_for_terminal_exit(
        &self,
        cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<TerminalExitStatus, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("terminal/wait_for_exit"))
    }

    /// `terminal/kill`: stop the command, keep the terminal.
    fn kill_terminal(
        &self,
        cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<KillTerminalResponse, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("terminal/kill"))
    }

    /// `terminal/release`: stop the command if it runs, forget the
    /// terminal.
    fn release_terminal(
        &self,
        cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<ReleaseTerminalResponse, RpcError> {
        let _ = (cx, request);
        Err(RpcError::method_not_found("terminal/release"))
    }

    /// Any other request: extensions (`_`-prefixed) and methods this crate
    /// does not type.
    fn ext_method(
        &self,
        cx: &RequestContext,
        method: &str,
        params: Value,
    ) -> Result<Value, RpcError> {
        let _ = (cx, params);
        Err(RpcError::method_not_found(method))
    }

    /// Any other notification.
    fn ext_notification(&self, method: &str, params: Value) {
        let _ = (method, params);
    }

    /// A line the agent wrote to its standard error (a spawned agent only),
    /// cut at
    /// [`ConnectionOptions::max_log_line_bytes`](crate::ConnectionOptions::max_log_line_bytes).
    /// Untrusted agent text: sanitise it before it reaches a terminal.
    fn agent_log(&self, line: &str) {
        let _ = line;
    }

    /// A message from the agent that could not be used: not JSON, not
    /// JSON-RPC, too large, a notification whose parameters do not fit, ….
    /// The connection skips it and carries on.
    fn protocol_error(&self, error: &ProtocolError) {
        let _ = error;
    }

    /// The agent closed its output, or exited: called once, on the
    /// reader thread, after every message before it was handled. Every
    /// call still waiting has been woken with
    /// [`Error::Closed`](crate::Error::Closed). A handler still running on
    /// its own thread (a permission prompt, a command) is the client's to
    /// end: its answer has no one to go to.
    fn disconnected(&self) {}
}

/// Forwards every method to the client behind the pointer, so an
/// `Arc<dyn Client>` or a `Box<C>` is a client too.
macro_rules! forward_client {
    ($ptr:ident) => {
        impl<C: Client + ?Sized> Client for $ptr<C> {
            fn session_update(&self, notification: SessionNotification) {
                (**self).session_update(notification)
            }
            fn request_permission(
                &self,
                cx: &RequestContext,
                request: RequestPermissionRequest,
            ) -> Result<RequestPermissionResponse, RpcError> {
                (**self).request_permission(cx, request)
            }
            fn read_text_file(
                &self,
                cx: &RequestContext,
                request: ReadTextFileRequest,
            ) -> Result<ReadTextFileResponse, RpcError> {
                (**self).read_text_file(cx, request)
            }
            fn write_text_file(
                &self,
                cx: &RequestContext,
                request: WriteTextFileRequest,
            ) -> Result<WriteTextFileResponse, RpcError> {
                (**self).write_text_file(cx, request)
            }
            fn create_terminal(
                &self,
                cx: &RequestContext,
                request: CreateTerminalRequest,
            ) -> Result<CreateTerminalResponse, RpcError> {
                (**self).create_terminal(cx, request)
            }
            fn terminal_output(
                &self,
                cx: &RequestContext,
                request: TerminalRequest,
            ) -> Result<TerminalOutputResponse, RpcError> {
                (**self).terminal_output(cx, request)
            }
            fn wait_for_terminal_exit(
                &self,
                cx: &RequestContext,
                request: TerminalRequest,
            ) -> Result<TerminalExitStatus, RpcError> {
                (**self).wait_for_terminal_exit(cx, request)
            }
            fn kill_terminal(
                &self,
                cx: &RequestContext,
                request: TerminalRequest,
            ) -> Result<KillTerminalResponse, RpcError> {
                (**self).kill_terminal(cx, request)
            }
            fn release_terminal(
                &self,
                cx: &RequestContext,
                request: TerminalRequest,
            ) -> Result<ReleaseTerminalResponse, RpcError> {
                (**self).release_terminal(cx, request)
            }
            fn ext_method(
                &self,
                cx: &RequestContext,
                method: &str,
                params: Value,
            ) -> Result<Value, RpcError> {
                (**self).ext_method(cx, method, params)
            }
            fn ext_notification(&self, method: &str, params: Value) {
                (**self).ext_notification(method, params)
            }
            fn agent_log(&self, line: &str) {
                (**self).agent_log(line)
            }
            fn protocol_error(&self, error: &ProtocolError) {
                (**self).protocol_error(error)
            }
            fn disconnected(&self) {
                (**self).disconnected()
            }
        }
    };
}

forward_client!(Arc);
forward_client!(Box);

struct ContextState {
    id: Value,
    method: String,
    cancelled: Mutex<bool>,
    changed: Condvar,
}

/// A request from the agent, as its handler sees it: its JSON-RPC id, its
/// method, and whether it has been withdrawn, by the agent
/// (`$/cancel_request`) or by the app cancelling the turn
/// ([`Connection::cancel`](crate::Connection::cancel), for a permission
/// request). A handler blocked on the user or on a command can watch it
/// and stop early; the answer it then gives is still sent, as the protocol
/// allows.
///
/// Cloning shares the state: a clone moved to another thread sees the
/// cancellation too.
#[derive(Clone)]
pub struct RequestContext {
    state: Arc<ContextState>,
}

impl RequestContext {
    /// A context for a request with this id and method, not cancelled: what
    /// the connection makes for each request, and what a test of a handler
    /// passes it.
    pub fn new(id: impl Into<Value>, method: impl Into<String>) -> RequestContext {
        RequestContext {
            state: Arc::new(ContextState {
                id: id.into(),
                method: method.into(),
                cancelled: Mutex::new(false),
                changed: Condvar::new(),
            }),
        }
    }

    /// The request's JSON-RPC id, as the agent sent it.
    pub fn id(&self) -> &Value {
        &self.state.id
    }

    /// The request's method.
    pub fn method(&self) -> &str {
        &self.state.method
    }

    /// Whether the request has been withdrawn.
    pub fn is_cancelled(&self) -> bool {
        *self
            .state
            .cancelled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits up to `timeout` for the request to be withdrawn: true once it
    /// is.
    pub fn wait_cancelled(&self, timeout: Duration) -> bool {
        let deadline = Instant::now().checked_add(timeout);
        let mut cancelled = self
            .state
            .cancelled
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while !*cancelled {
            let left = match deadline {
                Some(deadline) => deadline.saturating_duration_since(Instant::now()),
                None => Duration::from_secs(3600),
            };
            if left.is_zero() {
                return false;
            }
            cancelled = self
                .state
                .changed
                .wait_timeout(cancelled, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Marks the request withdrawn, as the connection does on
    /// `$/cancel_request`, and wakes every
    /// [`wait_cancelled`](Self::wait_cancelled).
    pub fn cancel(&self) {
        *self
            .state
            .cancelled
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.state.changed.notify_all();
    }
}

impl fmt::Debug for RequestContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestContext")
            .field("id", self.id())
            .field("method", &self.method())
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_context_wakes_on_cancel() {
        let cx = RequestContext::new(7, "session/request_permission");
        assert_eq!(cx.id(), &Value::from(7));
        assert!(!cx.wait_cancelled(Duration::from_millis(5)));
        let other = cx.clone();
        let waiter = std::thread::spawn(move || other.wait_cancelled(Duration::from_secs(10)));
        cx.cancel();
        assert!(waiter.join().unwrap());
        assert!(cx.is_cancelled());
    }
}
