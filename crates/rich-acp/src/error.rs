//! Errors: [`RpcError`], a JSON-RPC error object either side sends,
//! [`Error`], what a call on a [`Connection`](crate::Connection) can fail
//! with, and [`ProtocolError`], a message from the agent the connection
//! could not use.

use std::fmt;
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A JSON-RPC 2.0 error object: what the agent answered a request with, or
/// what a [`Client`](crate::Client) handler answers the agent with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    /// The code. ACP's are the associated constants; an unknown one is a
    /// generic failure.
    pub code: i64,
    /// A short description.
    pub message: String,
    /// More, shaped by the code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    /// The message is not valid JSON.
    pub const PARSE_ERROR: i64 = -32700;
    /// Not a valid request, or a request before `initialize`.
    pub const INVALID_REQUEST: i64 = -32600;
    /// The receiver does not implement the method, or did not advertise it.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Malformed or unsupported parameters.
    pub const INVALID_PARAMS: i64 = -32602;
    /// The receiver failed unexpectedly.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// The request was cancelled.
    pub const REQUEST_CANCELLED: i64 = -32800;
    /// Authenticate first.
    pub const AUTH_REQUIRED: i64 = -32000;
    /// A session, file or terminal named does not exist.
    pub const RESOURCE_NOT_FOUND: i64 = -32002;

    /// An error with a code and a message.
    pub fn new(code: i64, message: impl Into<String>) -> RpcError {
        RpcError {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// The same error with `data`.
    pub fn with_data(mut self, data: Value) -> RpcError {
        self.data = Some(data);
        self
    }

    /// `-32601` for `method`.
    pub fn method_not_found(method: &str) -> RpcError {
        RpcError::new(Self::METHOD_NOT_FOUND, "Method not found")
            .with_data(Value::String(method.to_owned()))
    }

    /// `-32602` with a reason.
    pub fn invalid_params(reason: impl Into<String>) -> RpcError {
        RpcError::new(Self::INVALID_PARAMS, reason)
    }

    /// `-32603` with a reason.
    pub fn internal(reason: impl Into<String>) -> RpcError {
        RpcError::new(Self::INTERNAL_ERROR, reason)
    }

    /// `-32002` with a reason.
    pub fn not_found(reason: impl Into<String>) -> RpcError {
        RpcError::new(Self::RESOURCE_NOT_FOUND, reason)
    }

    /// `-32800`.
    pub fn cancelled() -> RpcError {
        RpcError::new(Self::REQUEST_CANCELLED, "Request cancelled")
    }

    /// Whether the agent asks the client to authenticate first.
    pub fn is_auth_required(&self) -> bool {
        self.code == Self::AUTH_REQUIRED
    }
}

/// The agent's message with its control and format characters made
/// visible (`<U+001B>`); `message` keeps the raw text.
impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", visible(&self.message), self.code)
    }
}

impl std::error::Error for RpcError {}

impl From<io::Error> for RpcError {
    fn from(error: io::Error) -> RpcError {
        match error.kind() {
            io::ErrorKind::NotFound => RpcError::not_found(error.to_string()),
            io::ErrorKind::PermissionDenied
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::InvalidData => RpcError::invalid_params(error.to_string()),
            _ => RpcError::internal(error.to_string()),
        }
    }
}

/// What a call on a [`Connection`](crate::Connection) can fail with.
///
/// `Display` makes control and format characters in the agent's text
/// visible (`<U+001B>`), so printing an error cannot drive the terminal;
/// the wrapped values keep the raw text.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Starting the agent, or reading or writing its streams, failed.
    Io(io::Error),
    /// A message could not be written or a result could not be read as its
    /// type.
    Json(serde_json::Error),
    /// The agent answered with an error.
    Rpc(RpcError),
    /// The agent chose a protocol version this crate does not speak, or a
    /// newer one than the client offered.
    #[non_exhaustive]
    UnsupportedVersion {
        /// What the client offered.
        offered: u16,
        /// What the agent answered.
        answered: u16,
        /// Every version this crate speaks
        /// ([`SUPPORTED_PROTOCOL_VERSIONS`](crate::SUPPORTED_PROTOCOL_VERSIONS)).
        supported: std::ops::RangeInclusive<u16>,
    },
    /// The connection is closed: the agent exited or closed its output.
    Closed,
    /// No answer came in time.
    Timeout,
    /// The agent's answer to this call could not be read: it was larger
    /// than [`ConnectionOptions::max_message_bytes`](crate::ConnectionOptions::max_message_bytes).
    Protocol(ProtocolError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "agent I/O failed: {}", visible(&error.to_string())),
            Error::Json(error) => write!(f, "bad ACP message: {}", visible(&error.to_string())),
            Error::Rpc(error) => write!(f, "the agent answered: {error}"),
            Error::UnsupportedVersion {
                offered,
                answered,
                supported,
            } => write!(
                f,
                "the agent answered ACP version {answered}; this client offered version \
                 {offered} and speaks versions {} to {}",
                supported.start(),
                supported.end()
            ),
            Error::Closed => f.write_str("the agent closed the connection"),
            Error::Timeout => f.write_str("the agent did not answer in time"),
            Error::Protocol(error) => write!(f, "the agent's answer was not read: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            Error::Json(error) => Some(error),
            Error::Rpc(error) => Some(error),
            Error::Protocol(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Error {
        Error::Json(error)
    }
}

impl From<RpcError> for Error {
    fn from(error: RpcError) -> Error {
        Error::Rpc(error)
    }
}

/// A message from the agent the connection could not use: reported to
/// [`Client::protocol_error`](crate::Client::protocol_error), and skipped.
/// The connection carries on.
///
/// `Display` makes control and format characters visible (`<U+001B>`), so
/// the agent's text cannot drive the terminal it is printed to; the typed
/// fields keep the raw values.
#[derive(Debug)]
#[non_exhaustive]
pub enum ProtocolError {
    /// A line that is not JSON.
    NotJson {
        /// What serde_json said.
        source: serde_json::Error,
    },
    /// JSON that is not a JSON-RPC message: not an object, or neither a
    /// request nor a response.
    NotJsonRpc,
    /// A response to a request this client never sent.
    UnknownResponse {
        /// Its id.
        id: Value,
    },
    /// A response to a request this client stopped waiting for (a control
    /// call that timed out, or a [`Pending`](crate::Pending) dropped).
    LateAnswer {
        /// The request's id.
        id: u64,
    },
    /// A notification whose parameters do not fit its method's type.
    BadParams {
        /// The method.
        method: String,
        /// What serde_json said.
        source: serde_json::Error,
    },
    /// One element of a list in a notification did not fit its type and
    /// was skipped; the rest of the notification was handled.
    Skipped {
        /// The method.
        method: String,
        /// Where the element was, as a JSON pointer (`/update/content/1`).
        path: String,
        /// What serde_json said.
        source: serde_json::Error,
    },
    /// A message larger than
    /// [`ConnectionOptions::max_message_bytes`](crate::ConnectionOptions::max_message_bytes):
    /// read to its end and dropped. A request with an id that could be
    /// read is answered "invalid request".
    Oversized {
        /// Its size.
        bytes: usize,
        /// The limit.
        limit: usize,
    },
    /// A request whose id is the id of a request still being handled: it
    /// is answered "invalid request", and the first is kept.
    DuplicateId {
        /// The id.
        id: Value,
    },
    /// A client callback panicked. The connection caught it and carried on
    /// (a request whose handler panicked is answered "internal error").
    ClientPanicked {
        /// The callback: `session_update`, `request_permission`, ….
        callback: &'static str,
    },
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtocolError::NotJson { source } => {
                write!(
                    f,
                    "a message that is not JSON: {}",
                    visible(&source.to_string())
                )
            }
            ProtocolError::NotJsonRpc => {
                f.write_str("a message that is neither a JSON-RPC request nor a response")
            }
            ProtocolError::UnknownResponse { id } => write!(
                f,
                "a response to an unknown request: {}",
                visible(&id.to_string())
            ),
            ProtocolError::LateAnswer { id } => {
                write!(
                    f,
                    "a response to request {id}, which is no longer waited for"
                )
            }
            ProtocolError::BadParams { method, source } => write!(
                f,
                "bad parameters for {}: {}",
                visible(method),
                visible(&source.to_string())
            ),
            ProtocolError::Skipped {
                method,
                path,
                source,
            } => write!(
                f,
                "skipped {} in {}: {}",
                visible(path),
                visible(method),
                visible(&source.to_string())
            ),
            ProtocolError::Oversized { bytes, limit } => write!(
                f,
                "a message of {bytes} bytes, over the limit of {limit}, was dropped"
            ),
            ProtocolError::DuplicateId { id } => write!(
                f,
                "a request reused the id of one still open: {}",
                visible(&id.to_string())
            ),
            ProtocolError::ClientPanicked { callback } => {
                write!(f, "the client's {callback} panicked")
            }
        }
    }
}

impl std::error::Error for ProtocolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ProtocolError::NotJson { source }
            | ProtocolError::BadParams { source, .. }
            | ProtocolError::Skipped { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Whether `c` is a format character (Unicode general category Cf, as of
/// Unicode 16).
fn is_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00ad
            | 0x0600..=0x0605
            | 0x061c
            | 0x06dd
            | 0x070f
            | 0x0890..=0x0891
            | 0x08e2
            | 0x180e
            | 0x200b..=0x200f
            | 0x202a..=0x202e
            | 0x2060..=0x2064
            | 0x2066..=0x206f
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0x110bd
            | 0x110cd
            | 0x13430..=0x1343f
            | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a
            | 0xe0001
            | 0xe0020..=0xe007f
    )
}

/// `text` with every control character (Cc, line feeds and tabs included)
/// and format character (Cf) written as `<U+XXXX>`: what the `Display` of
/// this crate's errors prints of the agent's text.
pub(crate) fn visible(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.chars().any(|c| c.is_control() || is_format(c)) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if c.is_control() || is_format(c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_shows_the_agents_controls_visibly() {
        let error = RpcError::new(-32603, "bad\u{1b}]52;c;aGk=\u{7} \u{202e}txt");
        assert_eq!(
            error.to_string(),
            "bad<U+001B>]52;c;aGk=<U+0007> <U+202E>txt (-32603)"
        );
        // The typed field keeps the raw text.
        assert!(error.message.contains('\u{1b}'));
        assert!(!Error::Rpc(error).to_string().contains('\u{1b}'));
        let json = serde_json::from_str::<u8>("\"\u{9b}x\"").unwrap_err();
        assert!(!Error::Json(json).to_string().contains('\u{9b}'));
        let skipped = ProtocolError::UnknownResponse {
            id: Value::from("\u{1b}[2J"),
        };
        assert!(!skipped.to_string().contains('\u{1b}'));
    }
}
