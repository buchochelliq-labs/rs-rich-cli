//! The ACP version 1 messages a client sends and receives, as serde types.
//!
//! Written from the public specification (agentclientprotocol.com, schema
//! [`SCHEMA_VERSION`]). Field names follow the wire's `camelCase`;
//! discriminators its `snake_case`. Reading is tolerant, as the spec's
//! evolution rules need:
//!
//! - unknown fields are ignored, silently, as the spec requires (`_meta`
//!   included, which a round trip drops);
//! - an unknown variant of a tagged union ([`SessionUpdate`],
//!   [`ContentBlock`], [`ToolCallContent`], [`McpServer`]) arrives as
//!   `Unknown`, with its tag and the raw JSON, and an unknown shape of
//!   [`ResourceContents`] as `ResourceContents::Unknown`;
//! - an unknown string in an open enum ([`ToolKind`], [`StopReason`], …)
//!   arrives as `Unknown(String)`, kept as sent;
//! - an omitted optional field and `null` both read as `None`.
//!
//! **Promotion.** A kind that arrives as `Unknown` in this release may
//! become a named variant in a minor one, when this crate types it. Code
//! that matches `Unknown { kind: "x", .. }` then stops matching it: match
//! on [`SessionUpdate::kind`] and read the raw value with
//! `serde_json::to_value(&update)`, which works before and after.

use std::fmt;
use std::ops::RangeInclusive;
use std::path::PathBuf;

use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// The newest protocol version this crate speaks: the top of
/// [`SUPPORTED_PROTOCOL_VERSIONS`], what [`InitializeRequest::new`] offers.
pub const PROTOCOL_VERSION: u16 = 1;

/// Every protocol version this crate speaks. `initialize` accepts an agent's
/// answer in this range and no higher than what was offered. A 1.x minor
/// release may widen it (ACP v2 beside v1, in a module of its own); v2 that
/// cannot live beside v1 is rs-rich-acp 2.0.
pub const SUPPORTED_PROTOCOL_VERSIONS: RangeInclusive<u16> = 1..=PROTOCOL_VERSION;

/// The ACP schema release the typed messages follow. A minor release of
/// this crate follows the schema's additive changes within protocol v1 (new
/// fields, variants, methods and capabilities) and raises this.
pub const SCHEMA_VERSION: &str = "1.15.0";

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// The identifier as a string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<&str> for $name {
            fn from(id: &str) -> Self {
                Self(id.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(id: String) -> Self {
                Self(id)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id_type!(
    /// A session, as the agent named it in `session/new`.
    SessionId
);
id_type!(
    /// A tool call, unique within its session.
    ToolCallId
);
id_type!(
    /// A terminal, as the client named it in `terminal/create`.
    TerminalId
);
id_type!(
    /// One of a permission request's options.
    PermissionOptionId
);
id_type!(
    /// An authentication method the agent advertised.
    AuthMethodId
);
id_type!(
    /// A session mode the agent advertised.
    SessionModeId
);

macro_rules! open_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $variant:ident = $wire:literal),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$vm])* $variant,)*
            /// A value this version does not know, kept as sent.
            Unknown(String),
        }

        impl $name {
            /// The value as it is written on the wire.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire,)*
                    Self::Unknown(value) => value,
                }
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                match value {
                    $($wire => Self::$variant,)*
                    other => Self::Unknown(other.to_owned()),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = String::deserialize(deserializer)?;
                Ok(Self::from(value.as_str()))
            }
        }
    };
}

/// Writes a variant's struct with its tag first.
fn tagged<T: Serialize, S: Serializer>(
    tag: &str,
    kind: &str,
    inner: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut map = Map::new();
    map.insert(tag.to_owned(), Value::String(kind.to_owned()));
    match serde_json::to_value(inner).map_err(S::Error::custom)? {
        Value::Object(fields) => {
            for (key, value) in fields {
                if key != tag {
                    map.insert(key, value);
                }
            }
        }
        _ => return Err(S::Error::custom("a tagged variant must be an object")),
    }
    Value::Object(map).serialize(serializer)
}

macro_rules! tagged_enum {
    ($(#[$m:meta])* $name:ident, tag = $tag:literal {
        $($(#[$vm:meta])* $variant:ident($ty:ty) = $wire:literal),* $(,)?
    }) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq)]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$vm])* $variant($ty),)*
            /// A variant this version does not know: its tag and the
            /// message as sent.
            Unknown {
                /// The tag's value.
                kind: String,
                /// The whole object, tag included.
                value: Value,
            },
        }

        impl $name {
            /// The tag's value on the wire.
            pub fn kind(&self) -> &str {
                match self {
                    $(Self::$variant(_) => $wire,)*
                    Self::Unknown { kind, .. } => kind,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                match self {
                    $(Self::$variant(inner) => tagged($tag, $wire, inner, serializer),)*
                    Self::Unknown { value, .. } => value.serialize(serializer),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = Value::deserialize(deserializer)?;
                let kind = value
                    .get($tag)
                    .and_then(Value::as_str)
                    .ok_or_else(|| D::Error::custom(concat!("missing `", $tag, "`")))?
                    .to_owned();
                match kind.as_str() {
                    $($wire => serde_json::from_value(value)
                        .map(Self::$variant)
                        .map_err(D::Error::custom),)*
                    _ => Ok(Self::Unknown { kind, value }),
                }
            }
        }
    };
}

macro_rules! empty_response {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        ///
        /// Empty in this version; it may gain fields in a minor release.
        /// Any object (or `null`) reads as it.
        #[derive(Clone, Debug, PartialEq, Eq, Default)]
        #[non_exhaustive]
        pub struct $name {}

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                Map::new().serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                serde::de::IgnoredAny::deserialize(deserializer)?;
                Ok($name {})
            }
        }
    };
}

// ---------------------------------------------------------------------------
// initialize, authenticate

/// A program's name and version, as `clientInfo` and `agentInfo` carry
/// them. Self-reported: never a basis for a security decision.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Implementation {
    /// The programmatic name.
    pub name: String,
    /// A name for people, when it differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The version.
    pub version: String,
}

impl Implementation {
    /// A name and version, with no title.
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Implementation {
        Implementation {
            name: name.into(),
            title: None,
            version: version.into(),
        }
    }

    /// With a name for people.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Implementation {
        self.title = Some(title.into());
        self
    }

    /// The title if there is one, else the name.
    pub fn display_name(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }
}

/// The file-system methods a client offers.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FileSystemCapabilities {
    /// `fs/read_text_file` is available.
    #[serde(default)]
    pub read_text_file: bool,
    /// `fs/write_text_file` is available.
    #[serde(default)]
    pub write_text_file: bool,
}

impl FileSystemCapabilities {
    /// Offer `fs/read_text_file`.
    #[must_use]
    pub fn read_text_file(mut self, on: bool) -> FileSystemCapabilities {
        self.read_text_file = on;
        self
    }

    /// Offer `fs/write_text_file`.
    #[must_use]
    pub fn write_text_file(mut self, on: bool) -> FileSystemCapabilities {
        self.write_text_file = on;
        self
    }
}

/// How a client can help the user sign in.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AuthCapabilities {
    /// The client runs an agent's `terminal` sign-in methods: the agent's
    /// own command with the method's [`args`](AuthMethod::args), in a
    /// terminal the user types in. Agents leave such methods out unless
    /// it is offered.
    #[serde(default)]
    pub terminal: bool,
}

impl AuthCapabilities {
    /// Offer to run the agent's `terminal` sign-in methods.
    #[must_use]
    pub fn terminal(mut self, on: bool) -> AuthCapabilities {
        self.terminal = on;
        self
    }

    fn is_none(&self) -> bool {
        *self == AuthCapabilities::default()
    }
}

/// What a client offers the agent. The default offers nothing: every
/// capability is opt-in.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ClientCapabilities {
    /// File reads and writes.
    #[serde(default)]
    pub fs: FileSystemCapabilities,
    /// All the `terminal/*` methods.
    #[serde(default)]
    pub terminal: bool,
    /// Sign-in help ([`AuthCapabilities`]); left out of the message when
    /// none is offered.
    #[serde(default, skip_serializing_if = "AuthCapabilities::is_none")]
    pub auth: AuthCapabilities,
}

impl ClientCapabilities {
    /// Nothing offered: a documented synonym of `default()`.
    pub fn none() -> ClientCapabilities {
        ClientCapabilities::default()
    }

    /// Offer `fs/read_text_file`.
    #[must_use]
    pub fn read_files(mut self, on: bool) -> ClientCapabilities {
        self.fs.read_text_file = on;
        self
    }

    /// Offer `fs/write_text_file`.
    #[must_use]
    pub fn write_files(mut self, on: bool) -> ClientCapabilities {
        self.fs.write_text_file = on;
        self
    }

    /// Offer the `terminal/*` methods.
    #[must_use]
    pub fn terminals(mut self, on: bool) -> ClientCapabilities {
        self.terminal = on;
        self
    }

    /// Offer to run the agent's `terminal` sign-in methods
    /// ([`AuthCapabilities::terminal`]).
    #[must_use]
    pub fn terminal_sign_in(mut self, on: bool) -> ClientCapabilities {
        self.auth.terminal = on;
        self
    }

    /// Whether the agent may call `method` under these capabilities. Methods
    /// that are not gated by a capability (`session/request_permission`,
    /// extensions) are allowed.
    pub fn allows(&self, method: &str) -> bool {
        match method {
            "fs/read_text_file" => self.fs.read_text_file,
            "fs/write_text_file" => self.fs.write_text_file,
            _ if method.starts_with("terminal/") => self.terminal,
            _ => true,
        }
    }
}

/// `initialize`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct InitializeRequest {
    /// The newest version the client speaks: always [`PROTOCOL_VERSION`]
    /// when built here.
    pub(crate) protocol_version: u16,
    /// What the client offers.
    #[serde(default)]
    pub client_capabilities: ClientCapabilities,
    /// The client's name and version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_info: Option<Implementation>,
}

impl InitializeRequest {
    /// The newest version this crate speaks ([`PROTOCOL_VERSION`]), the
    /// given capabilities, and this client's name.
    pub fn new(capabilities: ClientCapabilities, client: Implementation) -> InitializeRequest {
        InitializeRequest {
            protocol_version: PROTOCOL_VERSION,
            client_capabilities: capabilities,
            client_info: Some(client),
        }
    }

    /// The protocol version offered.
    pub fn protocol_version(&self) -> u16 {
        self.protocol_version
    }
}

/// The content types an agent accepts in a prompt beyond text and resource
/// links.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PromptCapabilities {
    /// `image` blocks.
    #[serde(default)]
    pub image: bool,
    /// `audio` blocks.
    #[serde(default)]
    pub audio: bool,
    /// `resource` (embedded) blocks.
    #[serde(default)]
    pub embedded_context: bool,
}

/// The MCP transports an agent connects to beyond stdio.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McpCapabilities {
    /// HTTP.
    #[serde(default)]
    pub http: bool,
    /// SSE (deprecated by MCP).
    #[serde(default)]
    pub sse: bool,
}

/// What an agent supports.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentCapabilities {
    /// `session/load` is available.
    #[serde(default)]
    pub load_session: bool,
    /// Prompt content beyond the baseline.
    #[serde(default)]
    pub prompt_capabilities: PromptCapabilities,
    /// MCP transports beyond stdio.
    #[serde(default)]
    pub mcp_capabilities: McpCapabilities,
    /// Further session methods (`resume`, `close`, `list`, …), as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_capabilities: Option<Value>,
}

/// An authentication method an agent offers.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AuthMethod {
    /// Its id, for `authenticate`.
    pub id: AuthMethodId,
    /// A name for people.
    pub name: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Who runs it: the agent through `authenticate` (the default, when
    /// absent) or the client in a terminal.
    #[serde(rename = "type", default)]
    pub kind: AuthMethodKind,
    /// For a `terminal` method: the arguments to run the agent's own
    /// command with, in a terminal, for the user to sign in. The client
    /// then retries what needed it; it does not call `authenticate`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

impl AuthMethod {
    /// Whether the client runs it in a terminal (`type` `terminal`),
    /// rather than the agent through `authenticate`.
    pub fn in_terminal(&self) -> bool {
        self.kind == AuthMethodKind::Terminal
    }
}

open_enum! {
    /// How an [`AuthMethod`] is run.
    AuthMethodKind {
        /// The agent handles it, through `authenticate` (the default).
        Agent = "agent",
        /// The client runs the agent's own command with the method's
        /// [`args`](AuthMethod::args), in a terminal the user types in.
        Terminal = "terminal",
    }
}

#[allow(clippy::derivable_impls)]
impl Default for AuthMethodKind {
    fn default() -> AuthMethodKind {
        AuthMethodKind::Agent
    }
}

/// `initialize`'s result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct InitializeResponse {
    /// The version the agent chose.
    pub protocol_version: u16,
    /// What the agent supports.
    #[serde(default)]
    pub agent_capabilities: AgentCapabilities,
    /// How to authenticate, if the agent needs it.
    #[serde(default, deserialize_with = "null_as_default")]
    pub auth_methods: Vec<AuthMethod>,
    /// The agent's name and version (self-reported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_info: Option<Implementation>,
}

empty_response!(
    /// `authenticate`'s result.
    AuthenticateResponse
);

/// `authenticate`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AuthenticateRequest {
    /// One of the methods `initialize` advertised.
    pub method_id: AuthMethodId,
}

impl AuthenticateRequest {
    /// Authenticate with `method_id`.
    pub fn new(method_id: impl Into<AuthMethodId>) -> AuthenticateRequest {
        AuthenticateRequest {
            method_id: method_id.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// sessions

/// An environment variable, for MCP servers and terminals. Its `Debug`
/// leaves the value out (`"<redacted>"`): an MCP server's variables are
/// often its secrets.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EnvVariable {
    /// Its name.
    pub name: String,
    /// Its value.
    pub value: String,
}

impl EnvVariable {
    /// A name and a value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> EnvVariable {
        EnvVariable {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// An HTTP header, for MCP servers over HTTP or SSE. Its `Debug` leaves the
/// value out (`"<redacted>"`): headers carry credentials.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HttpHeader {
    /// Its name.
    pub name: String,
    /// Its value.
    pub value: String,
}

impl HttpHeader {
    /// A name and a value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> HttpHeader {
        HttpHeader {
            name: name.into(),
            value: value.into(),
        }
    }
}

impl fmt::Debug for EnvVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvVariable")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .finish()
    }
}

impl fmt::Debug for HttpHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpHeader")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .finish()
    }
}

/// An MCP server the agent runs over stdio: every agent supports it.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpServerStdio {
    /// A name for people.
    pub name: String,
    /// The server's executable: an absolute path.
    pub command: PathBuf,
    /// Its arguments.
    #[serde(default, deserialize_with = "null_as_default")]
    pub args: Vec<String>,
    /// Its environment.
    #[serde(default, deserialize_with = "null_as_default")]
    pub env: Vec<EnvVariable>,
}

impl McpServerStdio {
    /// `command` (an absolute path), with no arguments and no environment.
    pub fn new(name: impl Into<String>, command: impl Into<PathBuf>) -> McpServerStdio {
        McpServerStdio {
            name: name.into(),
            command: command.into(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }

    /// With these arguments.
    #[must_use]
    pub fn args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> McpServerStdio {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    /// With this environment.
    #[must_use]
    pub fn env(mut self, env: Vec<EnvVariable>) -> McpServerStdio {
        self.env = env;
        self
    }
}

/// An MCP server over HTTP (needs the agent's `mcpCapabilities.http`).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpServerHttp {
    /// A name for people.
    pub name: String,
    /// Its URL.
    pub url: String,
    /// Headers to send.
    #[serde(default, deserialize_with = "null_as_default")]
    pub headers: Vec<HttpHeader>,
}

impl McpServerHttp {
    /// A server at `url`, with no headers.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> McpServerHttp {
        McpServerHttp {
            name: name.into(),
            url: url.into(),
            headers: Vec::new(),
        }
    }

    /// With these headers.
    #[must_use]
    pub fn headers(mut self, headers: Vec<HttpHeader>) -> McpServerHttp {
        self.headers = headers;
        self
    }
}

/// An MCP server over SSE (needs the agent's `mcpCapabilities.sse`; MCP
/// deprecates it).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpServerSse {
    /// A name for people.
    pub name: String,
    /// Its URL.
    pub url: String,
    /// Headers to send.
    #[serde(default, deserialize_with = "null_as_default")]
    pub headers: Vec<HttpHeader>,
}

impl McpServerSse {
    /// A server at `url`, with no headers.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> McpServerSse {
        McpServerSse {
            name: name.into(),
            url: url.into(),
            headers: Vec::new(),
        }
    }

    /// With these headers.
    #[must_use]
    pub fn headers(mut self, headers: Vec<HttpHeader>) -> McpServerSse {
        self.headers = headers;
        self
    }
}

/// An MCP server for the agent to connect to: one of the spec's transports,
/// told apart by `type` (absent for stdio).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum McpServer {
    /// Over stdio, which every agent supports.
    Stdio(McpServerStdio),
    /// Over HTTP.
    Http(McpServerHttp),
    /// Over SSE.
    Sse(McpServerSse),
    /// A transport this version does not know: its `type` and the object
    /// as sent.
    Unknown {
        /// The `type`.
        kind: String,
        /// The whole object.
        value: Value,
    },
}

impl McpServer {
    /// A server the agent runs over stdio.
    pub fn stdio(
        name: impl Into<String>,
        command: impl Into<PathBuf>,
        args: Vec<String>,
    ) -> McpServer {
        McpServer::Stdio(McpServerStdio::new(name, command).args(args))
    }

    /// A server over HTTP (needs the agent's `mcpCapabilities.http`).
    pub fn http(name: impl Into<String>, url: impl Into<String>) -> McpServer {
        McpServer::Http(McpServerHttp::new(name, url))
    }

    /// A server over SSE (needs the agent's `mcpCapabilities.sse`).
    pub fn sse(name: impl Into<String>, url: impl Into<String>) -> McpServer {
        McpServer::Sse(McpServerSse::new(name, url))
    }

    /// The transport as `type` writes it: `stdio` for stdio (which is sent
    /// without a `type`).
    pub fn kind(&self) -> &str {
        match self {
            McpServer::Stdio(_) => "stdio",
            McpServer::Http(_) => "http",
            McpServer::Sse(_) => "sse",
            McpServer::Unknown { kind, .. } => kind,
        }
    }
}

impl From<McpServerStdio> for McpServer {
    fn from(server: McpServerStdio) -> McpServer {
        McpServer::Stdio(server)
    }
}

impl From<McpServerHttp> for McpServer {
    fn from(server: McpServerHttp) -> McpServer {
        McpServer::Http(server)
    }
}

impl From<McpServerSse> for McpServer {
    fn from(server: McpServerSse) -> McpServer {
        McpServer::Sse(server)
    }
}

impl Serialize for McpServer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            McpServer::Stdio(server) => server.serialize(serializer),
            McpServer::Http(server) => tagged("type", "http", server, serializer),
            McpServer::Sse(server) => tagged("type", "sse", server, serializer),
            McpServer::Unknown { value, .. } => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for McpServer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = match value.get("type") {
            None | Some(Value::Null) => None,
            Some(Value::String(kind)) => Some(kind.clone()),
            Some(_) => return Err(D::Error::custom("`type` must be a string")),
        };
        match kind.as_deref() {
            None | Some("stdio") => serde_json::from_value(value)
                .map(McpServer::Stdio)
                .map_err(D::Error::custom),
            Some("http") => serde_json::from_value(value)
                .map(McpServer::Http)
                .map_err(D::Error::custom),
            Some("sse") => serde_json::from_value(value)
                .map(McpServer::Sse)
                .map_err(D::Error::custom),
            Some(_) => Ok(McpServer::Unknown {
                kind: kind.unwrap_or_default(),
                value,
            }),
        }
    }
}

/// `session/new`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NewSessionRequest {
    /// The session's working directory: absolute, and the first root of its
    /// root set.
    pub cwd: PathBuf,
    /// MCP servers for the agent to connect to.
    #[serde(default)]
    pub mcp_servers: Vec<McpServer>,
}

impl NewSessionRequest {
    /// A session in `cwd` with no MCP servers.
    pub fn new(cwd: impl Into<PathBuf>) -> NewSessionRequest {
        NewSessionRequest {
            cwd: cwd.into(),
            mcp_servers: Vec::new(),
        }
    }

    /// With these MCP servers.
    #[must_use]
    pub fn mcp_servers(mut self, servers: Vec<McpServer>) -> NewSessionRequest {
        self.mcp_servers = servers;
        self
    }
}

/// A mode a session can be in.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionMode {
    /// Its id.
    pub id: SessionModeId,
    /// A name for people.
    pub name: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The modes a session offers and the one it is in.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionModeState {
    /// The current mode.
    pub current_mode_id: SessionModeId,
    /// Every mode.
    #[serde(default)]
    pub available_modes: Vec<SessionMode>,
}

/// `session/new`'s result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NewSessionResponse {
    /// The new session.
    pub session_id: SessionId,
    /// Its modes, if the agent has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<SessionModeState>,
    /// Its configuration options, as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_options: Option<Value>,
}

/// `session/load`'s parameters (needs the agent's `loadSession`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LoadSessionRequest {
    /// The session to load.
    pub session_id: SessionId,
    /// Its working directory.
    pub cwd: PathBuf,
    /// MCP servers for the agent to connect to.
    #[serde(default)]
    pub mcp_servers: Vec<McpServer>,
}

impl LoadSessionRequest {
    /// Load `session_id` in `cwd`, with no MCP servers.
    pub fn new(session_id: impl Into<SessionId>, cwd: impl Into<PathBuf>) -> LoadSessionRequest {
        LoadSessionRequest {
            session_id: session_id.into(),
            cwd: cwd.into(),
            mcp_servers: Vec::new(),
        }
    }

    /// With these MCP servers.
    #[must_use]
    pub fn mcp_servers(mut self, servers: Vec<McpServer>) -> LoadSessionRequest {
        self.mcp_servers = servers;
        self
    }
}

/// `session/load`'s result, sent after the history has been replayed as
/// `session/update` notifications.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LoadSessionResponse {
    /// The session's modes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<SessionModeState>,
}

empty_response!(
    /// `session/set_mode`'s result.
    SetSessionModeResponse
);

/// `session/set_mode`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SetSessionModeRequest {
    /// The session.
    pub session_id: SessionId,
    /// One of its available modes.
    pub mode_id: SessionModeId,
}

impl SetSessionModeRequest {
    /// Switch `session_id` to `mode_id`.
    pub fn new(
        session_id: impl Into<SessionId>,
        mode_id: impl Into<SessionModeId>,
    ) -> SetSessionModeRequest {
        SetSessionModeRequest {
            session_id: session_id.into(),
            mode_id: mode_id.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// content

/// Text, which clients render as Markdown.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TextContent {
    /// The text.
    pub text: String,
    /// Display hints, as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

impl TextContent {
    /// The text, with no annotations.
    pub fn new(text: impl Into<String>) -> TextContent {
        TextContent {
            text: text.into(),
            annotations: None,
        }
    }

    /// With display hints.
    #[must_use]
    pub fn annotations(mut self, annotations: Value) -> TextContent {
        self.annotations = Some(annotations);
        self
    }
}

/// An image, base64-encoded.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ImageContent {
    /// Base64 bytes.
    pub data: String,
    /// Its MIME type.
    pub mime_type: String,
    /// Where it came from. Not to be fetched without the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// Display hints, as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

impl ImageContent {
    /// Base64 `data` of type `mime_type`.
    pub fn new(data: impl Into<String>, mime_type: impl Into<String>) -> ImageContent {
        ImageContent {
            data: data.into(),
            mime_type: mime_type.into(),
            uri: None,
            annotations: None,
        }
    }

    /// With where it came from.
    #[must_use]
    pub fn uri(mut self, uri: impl Into<String>) -> ImageContent {
        self.uri = Some(uri.into());
        self
    }

    /// With display hints.
    #[must_use]
    pub fn annotations(mut self, annotations: Value) -> ImageContent {
        self.annotations = Some(annotations);
        self
    }
}

/// Audio, base64-encoded.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AudioContent {
    /// Base64 bytes.
    pub data: String,
    /// Its MIME type.
    pub mime_type: String,
    /// Display hints, as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

impl AudioContent {
    /// Base64 `data` of type `mime_type`.
    pub fn new(data: impl Into<String>, mime_type: impl Into<String>) -> AudioContent {
        AudioContent {
            data: data.into(),
            mime_type: mime_type.into(),
            annotations: None,
        }
    }

    /// With display hints.
    #[must_use]
    pub fn annotations(mut self, annotations: Value) -> AudioContent {
        self.annotations = Some(annotations);
        self
    }
}

/// A reference to a resource the agent can read.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResourceLink {
    /// Its URI.
    pub uri: String,
    /// A name for people.
    pub name: String,
    /// Its MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// A title for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// More about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl ResourceLink {
    /// A link to `uri`, named `name`.
    pub fn new(uri: impl Into<String>, name: impl Into<String>) -> ResourceLink {
        ResourceLink {
            uri: uri.into(),
            name: name.into(),
            mime_type: None,
            title: None,
            description: None,
            size: None,
        }
    }

    /// With its MIME type.
    #[must_use]
    pub fn mime_type(mut self, mime_type: impl Into<String>) -> ResourceLink {
        self.mime_type = Some(mime_type.into());
        self
    }

    /// With a title for people.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> ResourceLink {
        self.title = Some(title.into());
        self
    }

    /// With more about it.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> ResourceLink {
        self.description = Some(description.into());
        self
    }

    /// With its size in bytes.
    #[must_use]
    pub fn size(mut self, size: u64) -> ResourceLink {
        self.size = Some(size);
        self
    }
}

/// A text resource's contents.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TextResourceContents {
    /// Its URI.
    pub uri: String,
    /// The text.
    pub text: String,
    /// Its MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

impl TextResourceContents {
    /// `text`, the contents of `uri`.
    pub fn new(uri: impl Into<String>, text: impl Into<String>) -> TextResourceContents {
        TextResourceContents {
            uri: uri.into(),
            text: text.into(),
            mime_type: None,
        }
    }

    /// With its MIME type.
    #[must_use]
    pub fn mime_type(mut self, mime_type: impl Into<String>) -> TextResourceContents {
        self.mime_type = Some(mime_type.into());
        self
    }
}

/// A binary resource's contents, base64-encoded.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BlobResourceContents {
    /// Its URI.
    pub uri: String,
    /// Base64 bytes.
    pub blob: String,
    /// Its MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

impl BlobResourceContents {
    /// Base64 `blob`, the contents of `uri`.
    pub fn new(uri: impl Into<String>, blob: impl Into<String>) -> BlobResourceContents {
        BlobResourceContents {
            uri: uri.into(),
            blob: blob.into(),
            mime_type: None,
        }
    }

    /// With its MIME type.
    #[must_use]
    pub fn mime_type(mut self, mime_type: impl Into<String>) -> BlobResourceContents {
        self.mime_type = Some(mime_type.into());
        self
    }
}

/// An embedded resource's contents: text or bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum ResourceContents {
    /// Text.
    Text(TextResourceContents),
    /// Bytes.
    Blob(BlobResourceContents),
    /// A shape this version does not know, as sent.
    Unknown(Value),
}

/// A resource embedded in a message (needs the agent's `embeddedContext`
/// in a prompt).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EmbeddedResource {
    /// The contents.
    pub resource: ResourceContents,
    /// Display hints, as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

impl EmbeddedResource {
    /// `resource`, with no annotations.
    pub fn new(resource: ResourceContents) -> EmbeddedResource {
        EmbeddedResource {
            resource,
            annotations: None,
        }
    }

    /// With display hints.
    #[must_use]
    pub fn annotations(mut self, annotations: Value) -> EmbeddedResource {
        self.annotations = Some(annotations);
        self
    }
}

impl From<TextResourceContents> for ResourceContents {
    fn from(contents: TextResourceContents) -> ResourceContents {
        ResourceContents::Text(contents)
    }
}

impl From<BlobResourceContents> for ResourceContents {
    fn from(contents: BlobResourceContents) -> ResourceContents {
        ResourceContents::Blob(contents)
    }
}

tagged_enum! {
    /// A piece of displayable content: in prompts, message chunks and tool
    /// call results.
    ContentBlock, tag = "type" {
        /// Text (Markdown).
        Text(TextContent) = "text",
        /// An image.
        Image(ImageContent) = "image",
        /// Audio.
        Audio(AudioContent) = "audio",
        /// A link to a resource.
        ResourceLink(ResourceLink) = "resource_link",
        /// An embedded resource.
        Resource(EmbeddedResource) = "resource",
    }
}

impl ContentBlock {
    /// A text block.
    pub fn text(text: impl Into<String>) -> ContentBlock {
        ContentBlock::Text(TextContent::new(text))
    }

    /// The text, for a text block.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            ContentBlock::Text(text) => Some(&text.text),
            _ => None,
        }
    }
}

impl From<&str> for ContentBlock {
    fn from(text: &str) -> ContentBlock {
        ContentBlock::text(text)
    }
}

impl From<String> for ContentBlock {
    fn from(text: String) -> ContentBlock {
        ContentBlock::text(text)
    }
}

// ---------------------------------------------------------------------------
// prompt turns

/// `session/prompt`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PromptRequest {
    /// The session.
    pub session_id: SessionId,
    /// The user's message.
    pub prompt: Vec<ContentBlock>,
}

impl PromptRequest {
    /// A prompt of these blocks.
    pub fn new(session_id: impl Into<SessionId>, prompt: Vec<ContentBlock>) -> PromptRequest {
        PromptRequest {
            session_id: session_id.into(),
            prompt,
        }
    }

    /// A prompt of one text block.
    pub fn text(session_id: impl Into<SessionId>, text: impl Into<String>) -> PromptRequest {
        PromptRequest {
            session_id: session_id.into(),
            prompt: vec![ContentBlock::text(text)],
        }
    }
}

open_enum! {
    /// Why a prompt turn ended.
    StopReason {
        /// The model finished without asking for more tools.
        EndTurn = "end_turn",
        /// The token limit was reached.
        MaxTokens = "max_tokens",
        /// The turn's request limit was reached.
        MaxTurnRequests = "max_turn_requests",
        /// The agent refused.
        Refusal = "refusal",
        /// The client cancelled the turn.
        Cancelled = "cancelled",
    }
}

/// `session/prompt`'s result: the turn is over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PromptResponse {
    /// Why it ended.
    pub stop_reason: StopReason,
}

/// `session/cancel`'s parameters (a notification).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CancelNotification {
    /// The session whose turn to cancel.
    pub session_id: SessionId,
}

impl CancelNotification {
    /// Cancel `session_id`'s turn.
    pub fn new(session_id: impl Into<SessionId>) -> CancelNotification {
        CancelNotification {
            session_id: session_id.into(),
        }
    }
}

/// `session/update`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionNotification {
    /// The session.
    pub session_id: SessionId,
    /// What changed.
    pub update: SessionUpdate,
}

/// A chunk of a message (the user's in a replay, the agent's, or its
/// thoughts).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContentChunk {
    /// The chunk.
    pub content: ContentBlock,
    /// Chunks with the same id belong to one message; a new id starts
    /// another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
}

open_enum! {
    /// What sort of tool a call is, for its icon and presentation.
    ToolKind {
        /// Reading files or data.
        Read = "read",
        /// Changing files or content.
        Edit = "edit",
        /// Removing files or data.
        Delete = "delete",
        /// Moving or renaming files.
        Move = "move",
        /// Searching.
        Search = "search",
        /// Running commands or code.
        Execute = "execute",
        /// Internal reasoning or planning.
        Think = "think",
        /// Fetching external data.
        Fetch = "fetch",
        /// Switching the session's mode.
        SwitchMode = "switch_mode",
        /// Anything else (the default).
        Other = "other",
    }
}

// The enum comes from `open_enum!`, which cannot carry `#[default]`.
#[allow(clippy::derivable_impls)]
impl Default for ToolKind {
    fn default() -> ToolKind {
        ToolKind::Other
    }
}

open_enum! {
    /// Where a tool call is in its life.
    ToolCallStatus {
        /// Not started: its input is streaming or it awaits approval (the
        /// default).
        Pending = "pending",
        /// Running.
        InProgress = "in_progress",
        /// Done.
        Completed = "completed",
        /// Failed.
        Failed = "failed",
    }
}

#[allow(clippy::derivable_impls)]
impl Default for ToolCallStatus {
    fn default() -> ToolCallStatus {
        ToolCallStatus::Pending
    }
}

/// A file change, for a diff view.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Diff {
    /// The file: an absolute path.
    pub path: PathBuf,
    /// Its text before; `None` for a new file.
    #[serde(default)]
    pub old_text: Option<String>,
    /// Its text after.
    pub new_text: String,
}

/// A terminal whose output belongs in a tool call.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TerminalContent {
    /// The terminal, from `terminal/create`.
    pub terminal_id: TerminalId,
}

/// Content wrapped for a tool call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WrappedContent {
    /// The content.
    pub content: ContentBlock,
}

tagged_enum! {
    /// What a tool call produced.
    ToolCallContent, tag = "type" {
        /// Ordinary content.
        Content(WrappedContent) = "content",
        /// A file change.
        Diff(Diff) = "diff",
        /// A terminal's live output.
        Terminal(TerminalContent) = "terminal",
    }
}

/// A file a tool call is working on, for following the agent. Display only:
/// it grants nothing.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ToolCallLocation {
    /// The file: an absolute path.
    pub path: PathBuf,
    /// A 1-based line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// A new tool call.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ToolCall {
    /// Its id.
    pub tool_call_id: ToolCallId,
    /// What it is doing, for people (the agent's words).
    pub title: String,
    /// The tool's programmatic name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its kind.
    #[serde(default)]
    pub kind: ToolKind,
    /// Its status.
    #[serde(default)]
    pub status: ToolCallStatus,
    /// What it produced.
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: Vec<ToolCallContent>,
    /// The files it touches.
    #[serde(default, deserialize_with = "null_as_default")]
    pub locations: Vec<ToolCallLocation>,
    /// The tool's raw input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    /// The tool's raw output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Value>,
}

impl ToolCall {
    /// A pending call of kind `other`, as the agent's `tool_call` would
    /// start it.
    pub fn new(tool_call_id: impl Into<ToolCallId>, title: impl Into<String>) -> ToolCall {
        ToolCall {
            tool_call_id: tool_call_id.into(),
            title: title.into(),
            ..ToolCall::default()
        }
    }

    /// The call an update describes, for an update that arrives before its
    /// call (or a permission request's): the update applied to an empty
    /// call with its id.
    ///
    /// ```
    /// use rich_acp::{ToolCall, ToolCallStatus, ToolCallUpdate};
    ///
    /// let update: ToolCallUpdate = serde_json::from_str(
    ///     r#"{"toolCallId": "c1", "title": "Read", "status": "in_progress"}"#,
    /// )?;
    /// let mut call = ToolCall::from_update(&update);
    /// assert_eq!(call.title, "Read");
    /// let done: ToolCallUpdate =
    ///     serde_json::from_str(r#"{"toolCallId": "c1", "status": "completed"}"#)?;
    /// call.apply(&done);
    /// assert_eq!(call.status, ToolCallStatus::Completed);
    /// assert_eq!(call.title, "Read");
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn from_update(update: &ToolCallUpdate) -> ToolCall {
        let mut call = ToolCall::new(update.tool_call_id.clone(), "");
        call.apply(update);
        call
    }

    /// Applies an update: each field it carries replaces this call's.
    pub fn apply(&mut self, update: &ToolCallUpdate) {
        if let Some(title) = &update.title {
            self.title.clone_from(title);
        }
        if let Some(name) = &update.name {
            self.name = Some(name.clone());
        }
        if let Some(kind) = &update.kind {
            self.kind = kind.clone();
        }
        if let Some(status) = &update.status {
            self.status = status.clone();
        }
        if let Some(content) = &update.content {
            self.content.clone_from(content);
        }
        if let Some(locations) = &update.locations {
            self.locations.clone_from(locations);
        }
        if let Some(raw) = &update.raw_input {
            self.raw_input = Some(raw.clone());
        }
        if let Some(raw) = &update.raw_output {
            self.raw_output = Some(raw.clone());
        }
    }
}

/// A change to a tool call: only the fields that changed. Also what a
/// permission request describes.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ToolCallUpdate {
    /// The call.
    pub tool_call_id: ToolCallId,
    /// A new title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A new kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ToolKind>,
    /// A new status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolCallStatus>,
    /// Replaces the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolCallContent>>,
    /// Replaces the locations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<ToolCallLocation>>,
    /// A new raw input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    /// A new raw output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Value>,
}

open_enum! {
    /// How much a plan entry matters.
    PlanEntryPriority {
        /// High.
        High = "high",
        /// Medium.
        Medium = "medium",
        /// Low.
        Low = "low",
    }
}

open_enum! {
    /// Where a plan entry stands.
    PlanEntryStatus {
        /// Not started.
        Pending = "pending",
        /// Under way.
        InProgress = "in_progress",
        /// Done.
        Completed = "completed",
    }
}

/// One step of a plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PlanEntry {
    /// What it does.
    pub content: String,
    /// How much it matters.
    pub priority: PlanEntryPriority,
    /// Where it stands.
    pub status: PlanEntryStatus,
}

/// The agent's plan. Each one replaces the last whole.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Plan {
    /// Every entry.
    #[serde(default)]
    pub entries: Vec<PlanEntry>,
}

/// A slash command the agent offers.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AvailableCommand {
    /// Its name, without the slash.
    pub name: String,
    /// What it does.
    #[serde(default)]
    pub description: String,
    /// Its input, as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

/// The slash commands are ready or have changed.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AvailableCommandsUpdate {
    /// Every command.
    #[serde(default)]
    pub available_commands: Vec<AvailableCommand>,
}

/// The session's mode changed.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CurrentModeUpdate {
    /// The new mode.
    pub current_mode_id: SessionModeId,
}

/// A cost, in a currency or another unit (credits).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Cost {
    /// How much.
    pub amount: f64,
    /// Of what: `USD`, `credits`, ….
    pub currency: String,
}

/// The session's context use and cost.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct UsageUpdate {
    /// Tokens in the context.
    pub used: u64,
    /// The context's size in tokens.
    pub size: u64,
    /// The cost so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}

/// The session's title or other metadata changed. Each field is a partial
/// update: `None` when the agent left it out or cleared it.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionInfoUpdate {
    /// A title for people (the agent's words).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// When the session was last active, as the agent wrote it (ISO 8601).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

tagged_enum! {
    /// What a `session/update` reports.
    SessionUpdate, tag = "sessionUpdate" {
        /// A chunk of the user's message (when a session is replayed).
        UserMessageChunk(ContentChunk) = "user_message_chunk",
        /// A chunk of the agent's answer.
        AgentMessageChunk(ContentChunk) = "agent_message_chunk",
        /// A chunk of the agent's reasoning.
        AgentThoughtChunk(ContentChunk) = "agent_thought_chunk",
        /// A new tool call.
        ToolCall(ToolCall) = "tool_call",
        /// A change to a tool call.
        ToolCallUpdate(ToolCallUpdate) = "tool_call_update",
        /// The plan, whole.
        Plan(Plan) = "plan",
        /// The slash commands.
        AvailableCommandsUpdate(AvailableCommandsUpdate) = "available_commands_update",
        /// The mode changed.
        CurrentModeUpdate(CurrentModeUpdate) = "current_mode_update",
        /// The session's title or other metadata.
        SessionInfoUpdate(SessionInfoUpdate) = "session_info_update",
        /// Context use and cost.
        UsageUpdate(UsageUpdate) = "usage_update",
    }
}

// ---------------------------------------------------------------------------
// permission

open_enum! {
    /// What a permission option does: a hint for its presentation. The
    /// option's name says its scope.
    PermissionOptionKind {
        /// Allow this once.
        AllowOnce = "allow_once",
        /// Allow, and the agent remembers.
        AllowAlways = "allow_always",
        /// Reject this once.
        RejectOnce = "reject_once",
        /// Reject, and the agent remembers.
        RejectAlways = "reject_always",
    }
}

impl PermissionOptionKind {
    /// Whether choosing it allows the operation. False for a kind this
    /// version does not know (`Unknown`): it fails closed.
    pub fn allows(&self) -> bool {
        matches!(
            self,
            PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
        )
    }
}

/// One choice in a permission request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PermissionOption {
    /// Its id, for the answer.
    pub option_id: PermissionOptionId,
    /// Its label (the agent's words).
    pub name: String,
    /// What it does.
    pub kind: PermissionOptionKind,
}

/// `session/request_permission`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RequestPermissionRequest {
    /// The session.
    pub session_id: SessionId,
    /// The operation, described as a tool call.
    pub tool_call: ToolCallUpdate,
    /// The choices.
    pub options: Vec<PermissionOption>,
}

impl RequestPermissionRequest {
    /// The first option of `kind`, if the agent offered one.
    pub fn option(&self, kind: &PermissionOptionKind) -> Option<&PermissionOption> {
        self.options.iter().find(|option| &option.kind == kind)
    }
}

/// The user's decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RequestPermissionOutcome {
    /// The turn was cancelled.
    Cancelled,
    /// The user chose an option.
    Selected {
        /// The option.
        #[serde(rename = "optionId")]
        option_id: PermissionOptionId,
    },
}

/// `session/request_permission`'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RequestPermissionResponse {
    /// The decision.
    pub outcome: RequestPermissionOutcome,
}

impl RequestPermissionResponse {
    /// The user chose `option`.
    pub fn selected(option: impl Into<PermissionOptionId>) -> RequestPermissionResponse {
        RequestPermissionResponse {
            outcome: RequestPermissionOutcome::Selected {
                option_id: option.into(),
            },
        }
    }

    /// The turn was cancelled.
    pub fn cancelled() -> RequestPermissionResponse {
        RequestPermissionResponse {
            outcome: RequestPermissionOutcome::Cancelled,
        }
    }
}

// ---------------------------------------------------------------------------
// fs

/// `fs/read_text_file`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReadTextFileRequest {
    /// The session (its root set bounds the path).
    pub session_id: SessionId,
    /// The file: an absolute path.
    pub path: PathBuf,
    /// The 1-based line to start at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// At most this many lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl ReadTextFileRequest {
    /// The whole of `path`.
    pub fn new(session_id: impl Into<SessionId>, path: impl Into<PathBuf>) -> ReadTextFileRequest {
        ReadTextFileRequest {
            session_id: session_id.into(),
            path: path.into(),
            line: None,
            limit: None,
        }
    }

    /// From this 1-based line.
    #[must_use]
    pub fn line(mut self, line: u32) -> ReadTextFileRequest {
        self.line = Some(line);
        self
    }

    /// At most this many lines.
    #[must_use]
    pub fn limit(mut self, limit: u32) -> ReadTextFileRequest {
        self.limit = Some(limit);
        self
    }
}

/// `fs/read_text_file`'s result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReadTextFileResponse {
    /// The text read.
    pub content: String,
}

impl ReadTextFileResponse {
    /// The text read.
    pub fn new(content: impl Into<String>) -> ReadTextFileResponse {
        ReadTextFileResponse {
            content: content.into(),
        }
    }
}

/// `fs/write_text_file`'s parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WriteTextFileRequest {
    /// The session (its root set bounds the path).
    pub session_id: SessionId,
    /// The file: an absolute path, created if missing.
    pub path: PathBuf,
    /// The text to write.
    pub content: String,
}

impl WriteTextFileRequest {
    /// Write `content` to `path`.
    pub fn new(
        session_id: impl Into<SessionId>,
        path: impl Into<PathBuf>,
        content: impl Into<String>,
    ) -> WriteTextFileRequest {
        WriteTextFileRequest {
            session_id: session_id.into(),
            path: path.into(),
            content: content.into(),
        }
    }
}

empty_response!(
    /// `fs/write_text_file`'s result.
    WriteTextFileResponse
);

// ---------------------------------------------------------------------------
// terminal

/// `terminal/create`'s parameters.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreateTerminalRequest {
    /// The session.
    pub session_id: SessionId,
    /// The program.
    pub command: String,
    /// Its arguments.
    #[serde(default, deserialize_with = "null_as_default")]
    pub args: Vec<String>,
    /// Its extra environment.
    #[serde(default, deserialize_with = "null_as_default")]
    pub env: Vec<EnvVariable>,
    /// Its working directory: absolute; the session's when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Keep at most this many bytes of output, dropping the oldest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_byte_limit: Option<u64>,
}

impl CreateTerminalRequest {
    /// Run `command` with no arguments, no extra environment, in the
    /// session's directory.
    pub fn new(
        session_id: impl Into<SessionId>,
        command: impl Into<String>,
    ) -> CreateTerminalRequest {
        CreateTerminalRequest {
            session_id: session_id.into(),
            command: command.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            output_byte_limit: None,
        }
    }

    /// With these arguments.
    #[must_use]
    pub fn args(
        mut self,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> CreateTerminalRequest {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    /// With these variables added to the environment.
    #[must_use]
    pub fn env(mut self, env: Vec<EnvVariable>) -> CreateTerminalRequest {
        self.env = env;
        self
    }

    /// In this directory.
    #[must_use]
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> CreateTerminalRequest {
        self.cwd = Some(cwd.into());
        self
    }

    /// Keeping at most this many bytes of output.
    #[must_use]
    pub fn output_byte_limit(mut self, bytes: u64) -> CreateTerminalRequest {
        self.output_byte_limit = Some(bytes);
        self
    }

    /// What will run, for a prompt: every variable the agent sets
    /// (`NAME=value`), then the program and its arguments, each quoted as a
    /// POSIX shell would need it, with control and format characters shown
    /// as `<U+XXXX>`. Not for running: the request runs as its fields say,
    /// with no shell. `["rm", "a b"]` reads `rm 'a b'`, and `["rm", "a",
    /// "b"]` `rm a b`.
    pub fn command_line(&self) -> String {
        let mut words: Vec<String> = self
            .env
            .iter()
            .map(|var| format!("{}={}", quote(&var.name), quote(&var.value)))
            .collect();
        words.push(quote(&self.command));
        words.extend(self.args.iter().map(|arg| quote(arg)));
        words.join(" ")
    }
}

/// `word` as a POSIX shell would need it quoted, its control and format
/// characters made visible.
fn quote(word: &str) -> String {
    let shown = crate::error::visible(word);
    let plain = !shown.is_empty()
        && shown
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if plain {
        shown.into_owned()
    } else {
        format!("'{}'", shown.replace('\'', "'\\''"))
    }
}

/// `terminal/create`'s result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreateTerminalResponse {
    /// The new terminal.
    pub terminal_id: TerminalId,
}

impl CreateTerminalResponse {
    /// The terminal made.
    pub fn new(terminal_id: impl Into<TerminalId>) -> CreateTerminalResponse {
        CreateTerminalResponse {
            terminal_id: terminal_id.into(),
        }
    }
}

/// The parameters of `terminal/output`, `terminal/wait_for_exit`,
/// `terminal/kill` and `terminal/release`: which terminal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TerminalRequest {
    /// The session.
    pub session_id: SessionId,
    /// The terminal.
    pub terminal_id: TerminalId,
}

impl TerminalRequest {
    /// Terminal `terminal_id` of `session_id`.
    pub fn new(
        session_id: impl Into<SessionId>,
        terminal_id: impl Into<TerminalId>,
    ) -> TerminalRequest {
        TerminalRequest {
            session_id: session_id.into(),
            terminal_id: terminal_id.into(),
        }
    }
}

/// How a terminal's command ended: `terminal/wait_for_exit`'s result, and
/// part of `terminal/output`'s.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TerminalExitStatus {
    /// Its exit code (none when a signal ended it).
    #[serde(default)]
    pub exit_code: Option<u32>,
    /// The signal that ended it.
    #[serde(default)]
    pub signal: Option<String>,
}

impl TerminalExitStatus {
    /// With this exit code.
    #[must_use]
    pub fn exit_code(mut self, code: u32) -> TerminalExitStatus {
        self.exit_code = Some(code);
        self
    }

    /// Ended by this signal (`SIGTERM`, say).
    #[must_use]
    pub fn signal(mut self, signal: impl Into<String>) -> TerminalExitStatus {
        self.signal = Some(signal.into());
        self
    }
}

/// `terminal/output`'s result.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TerminalOutputResponse {
    /// The output kept so far.
    pub output: String,
    /// Whether older output was dropped for the byte limit.
    pub truncated: bool,
    /// Set once the command has exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_status: Option<TerminalExitStatus>,
}

impl TerminalOutputResponse {
    /// The output kept, and whether older output was dropped.
    pub fn new(output: impl Into<String>, truncated: bool) -> TerminalOutputResponse {
        TerminalOutputResponse {
            output: output.into(),
            truncated,
            exit_status: None,
        }
    }

    /// The command has exited, so.
    #[must_use]
    pub fn exit_status(mut self, status: TerminalExitStatus) -> TerminalOutputResponse {
        self.exit_status = Some(status);
        self
    }
}

empty_response!(
    /// `terminal/kill`'s result.
    KillTerminalResponse
);

empty_response!(
    /// `terminal/release`'s result.
    ReleaseTerminalResponse
);

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_update_is_kept() {
        let raw = json!({"sessionUpdate": "brand_new", "x": 1});
        let update: SessionUpdate = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(update.kind(), "brand_new");
        assert_eq!(serde_json::to_value(&update).unwrap(), raw);
    }

    #[test]
    fn known_update_round_trips_with_its_tag() {
        let raw = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}, "extra": true});
        let update: SessionUpdate = serde_json::from_value(raw).unwrap();
        let SessionUpdate::AgentMessageChunk(chunk) = &update else {
            panic!("{update:?}");
        };
        assert_eq!(chunk.content.as_text(), Some("hi"));
        // The unknown field is dropped; the order of keys is not promised.
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}})
        );
    }

    #[test]
    fn session_info_updates_are_typed() {
        let update: SessionUpdate = serde_json::from_value(
            json!({"sessionUpdate": "session_info_update", "title": "Planning"}),
        )
        .unwrap();
        let SessionUpdate::SessionInfoUpdate(info) = &update else {
            panic!("{update:?}");
        };
        assert_eq!(info.title.as_deref(), Some("Planning"));
        assert_eq!(update.kind(), "session_info_update");
    }

    #[test]
    fn mcp_servers_are_a_union() {
        let stdio = McpServer::stdio("files", "/bin/mcp", vec!["--root".into()]);
        let raw = serde_json::to_value(&stdio).unwrap();
        assert!(raw.get("type").is_none(), "{raw}");
        assert_eq!(serde_json::from_value::<McpServer>(raw).unwrap(), stdio);
        let http = McpServer::http("web", "https://example.invalid/mcp");
        let raw = serde_json::to_value(&http).unwrap();
        assert_eq!(raw["type"], "http");
        assert_eq!(serde_json::from_value::<McpServer>(raw).unwrap(), http);
        let sse = McpServer::sse("old", "https://example.invalid/sse");
        assert_eq!(
            serde_json::from_value::<McpServer>(serde_json::to_value(&sse).unwrap()).unwrap(),
            sse
        );
        let raw = json!({"type": "websocket", "name": "ws", "url": "wss://x"});
        let unknown: McpServer = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(unknown.kind(), "websocket");
        assert_eq!(serde_json::to_value(&unknown).unwrap(), raw);
    }

    #[test]
    fn unknown_resource_contents_are_kept() {
        let raw = json!({"type": "resource", "resource": {"uri": "x:y", "stream": 1}});
        let block: ContentBlock = serde_json::from_value(raw).unwrap();
        let ContentBlock::Resource(resource) = &block else {
            panic!("{block:?}");
        };
        assert!(matches!(resource.resource, ResourceContents::Unknown(_)));
    }

    #[test]
    fn auth_method_kinds() {
        let method: AuthMethod = serde_json::from_value(json!({"id": "a", "name": "A"})).unwrap();
        assert_eq!(method.kind, AuthMethodKind::Agent);
        assert!(!method.in_terminal());
        let method: AuthMethod =
            serde_json::from_value(json!({"id": "t", "name": "T", "type": "terminal"})).unwrap();
        assert!(method.in_terminal());
        let method: AuthMethod =
            serde_json::from_value(json!({"id": "o", "name": "O", "type": "oauth"})).unwrap();
        assert_eq!(method.kind, AuthMethodKind::Unknown("oauth".into()));
    }

    #[test]
    fn secrets_stay_out_of_debug() {
        let server = McpServer::Stdio(
            McpServerStdio::new("db", "/bin/db").env(vec![EnvVariable::new("TOKEN", "s3cret")]),
        );
        let http = McpServer::Http(
            McpServerHttp::new("api", "https://example.invalid")
                .headers(vec![HttpHeader::new("Authorization", "Bearer s3cret")]),
        );
        let request = NewSessionRequest::new("/w").mcp_servers(vec![server, http]);
        let shown = format!("{request:?}");
        assert!(!shown.contains("s3cret"), "{shown}");
        assert!(
            shown.contains("TOKEN") && shown.contains("<redacted>"),
            "{shown}"
        );
    }

    #[test]
    fn the_version_range_tops_out_at_the_offered_version() {
        assert_eq!(*SUPPORTED_PROTOCOL_VERSIONS.end(), PROTOCOL_VERSION);
        assert!(SUPPORTED_PROTOCOL_VERSIONS.contains(&1));
    }

    #[test]
    fn open_enums_keep_unknown_strings() {
        let kind: ToolKind = serde_json::from_value(json!("teleport")).unwrap();
        assert_eq!(kind, ToolKind::Unknown("teleport".into()));
        assert_eq!(serde_json::to_value(&kind).unwrap(), json!("teleport"));
        let stop: StopReason = serde_json::from_value(json!("end_turn")).unwrap();
        assert_eq!(stop, StopReason::EndTurn);
    }

    #[test]
    fn tool_call_defaults_and_updates() {
        let mut call: ToolCall =
            serde_json::from_value(json!({"toolCallId": "c1", "title": "Read", "content": null}))
                .unwrap();
        assert_eq!(call.kind, ToolKind::Other);
        assert_eq!(call.status, ToolCallStatus::Pending);
        let update: ToolCallUpdate = serde_json::from_value(
            json!({"toolCallId": "c1", "status": "completed", "title": null}),
        )
        .unwrap();
        call.apply(&update);
        assert_eq!(call.status, ToolCallStatus::Completed);
        assert_eq!(call.title, "Read");
    }

    #[test]
    fn capabilities_are_opt_in() {
        let none = ClientCapabilities::default();
        assert_eq!(
            serde_json::to_value(&none).unwrap(),
            json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false})
        );
        assert!(!none.allows("fs/read_text_file"));
        assert!(!none.allows("terminal/create"));
        assert!(none.allows("session/request_permission"));
        assert!(
            ClientCapabilities::none()
                .terminals(true)
                .allows("terminal/output")
        );
    }

    #[test]
    fn permission_outcomes() {
        assert_eq!(
            serde_json::to_value(RequestPermissionResponse::selected("allow")).unwrap(),
            json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
        );
        assert_eq!(
            serde_json::to_value(RequestPermissionResponse::cancelled()).unwrap(),
            json!({"outcome": {"outcome": "cancelled"}})
        );
    }
}
