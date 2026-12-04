//! Typed, ordered events. Time and context are supplied by the caller.
use crate::layout::{OverflowPolicy, fit_segments};
use rich::{Console, ConsoleOptions, Renderable, Segment, Style, Text};
/// A field's value: the types a structured event carries, as `serde_json`'s
/// value does for JSON. Exhaustive: a new variant is a major release.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// No value (`null`, Python's `None`).
    Null,
    /// A boolean.
    Bool(bool),
    /// A signed integer.
    Integer(i64),
    /// An unsigned integer.
    Unsigned(u64),
    /// A signed integer wider than 64 bits.
    Integer128(i128),
    /// An unsigned integer wider than 64 bits.
    Unsigned128(u128),
    /// A floating-point number.
    Float(f64),
    /// A string.
    String(String),
    /// A sequence of values.
    List(Vec<Value>),
    /// Keys and values, in order.
    Map(Vec<(String, Value)>),
}
impl Value {
    pub(crate) fn format(&self, expanded: bool, depth: usize) -> String {
        match self {
            Self::Null => "null".into(),
            Self::Bool(v) => v.to_string(),
            Self::Integer(v) => v.to_string(),
            Self::Unsigned(v) => v.to_string(),
            Self::Integer128(v) => v.to_string(),
            Self::Unsigned128(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
            Self::String(v) => v.clone(),
            Self::List(values) => {
                let items: Vec<_> = values
                    .iter()
                    .map(|v| v.format(expanded, depth + 1))
                    .collect();
                collection("[", "]", items, expanded, depth)
            }
            Self::Map(values) => {
                let items: Vec<_> = values
                    .iter()
                    .map(|(k, v)| format!("{k}: {}", v.format(expanded, depth + 1)))
                    .collect();
                collection("{", "}", items, expanded, depth)
            }
        }
    }
}
fn collection(open: &str, close: &str, items: Vec<String>, expanded: bool, depth: usize) -> String {
    if !expanded || items.is_empty() {
        return format!("{open}{}{close}", items.join(", "));
    }
    let indent = "  ".repeat(depth.saturating_add(1));
    format!(
        "{open}\n{indent}{}\n{}{close}",
        items.join(&format!(",\n{indent}")),
        "  ".repeat(depth)
    )
}
/// An event's message: plain text, or rich markup to be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Text shown as it is.
    Literal(String),
    /// Console markup (`[bold]…[/]`), parsed when drawn.
    Markup(String),
}
/// How serious an event is. Variants are in increasing order, so `Warn <
/// Error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// The finest detail.
    Trace,
    /// Detail for debugging.
    Debug,
    /// Normal operation.
    Info,
    /// Something unexpected that did not stop the work.
    Warn,
    /// A failure.
    Error,
    /// A failure that ends the program.
    Fatal,
}
impl Severity {
    /// The lowercase name: `trace`, `debug`, `info`, `warn`, `error` or
    /// `fatal`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
            Self::Fatal => "fatal",
        }
    }
}
/// How an event is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventView {
    /// One line: time, level, message and fields.
    #[default]
    Compact,
    /// The message on its line, then each field on a line of its own.
    Expanded,
}
/// Where in the source an event was emitted.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceLocation {
    /// The source file.
    pub path: String,
    /// The 1-based line.
    pub line: usize,
    /// The 1-based column, when known.
    pub column: Option<usize>,
}

impl SourceLocation {
    /// `path` at `line`, with no column.
    pub fn new(path: impl Into<String>, line: usize) -> Self {
        SourceLocation {
            path: path.into(),
            line,
            column: None,
        }
    }

    /// Set `path`: the source file.
    #[must_use]
    pub fn path(mut self, path: String) -> Self {
        self.path = path;
        self
    }

    /// Set `line`: the 1-based line.
    #[must_use]
    pub fn line(mut self, line: usize) -> Self {
        self.line = line;
        self
    }

    /// Set `column`: the 1-based column, when known.
    #[must_use]
    pub fn column(mut self, column: Option<usize>) -> Self {
        self.column = column;
        self
    }
}
/// What the caller knows about an event besides its message and fields.
/// Every part is optional; build it from `Default` with the setters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EventContext {
    /// When it happened, as the caller formatted it.
    pub timestamp: Option<String>,
    /// How serious it is.
    pub severity: Option<Severity>,
    /// The target or logger name (`app::db`).
    pub target: Option<String>,
    /// The module path.
    pub module: Option<String>,
    /// Where in the source it was emitted.
    pub source: Option<SourceLocation>,
    /// The thread's name or id.
    pub thread: Option<String>,
    /// The async task's name or id.
    pub task: Option<String>,
    /// An id shared by related events (a request id).
    pub correlation_id: Option<String>,
}

impl EventContext {
    /// Set `timestamp`: when it happened, as the caller formatted it.
    #[must_use]
    pub fn timestamp(mut self, timestamp: Option<String>) -> Self {
        self.timestamp = timestamp;
        self
    }

    /// Set `severity`: how serious it is.
    #[must_use]
    pub fn severity(mut self, severity: Option<Severity>) -> Self {
        self.severity = severity;
        self
    }

    /// Set `target`: the target or logger name (`app::db`).
    #[must_use]
    pub fn target(mut self, target: Option<String>) -> Self {
        self.target = target;
        self
    }

    /// Set `module`: the module path.
    #[must_use]
    pub fn module(mut self, module: Option<String>) -> Self {
        self.module = module;
        self
    }

    /// Set `source`: where in the source it was emitted.
    #[must_use]
    pub fn source(mut self, source: Option<SourceLocation>) -> Self {
        self.source = source;
        self
    }

    /// Set `thread`: the thread's name or id.
    #[must_use]
    pub fn thread(mut self, thread: Option<String>) -> Self {
        self.thread = thread;
        self
    }

    /// Set `task`: the async task's name or id.
    #[must_use]
    pub fn task(mut self, task: Option<String>) -> Self {
        self.task = task;
        self
    }

    /// Set `correlation_id`: an id shared by related events (a request id).
    #[must_use]
    pub fn correlation_id(mut self, correlation_id: Option<String>) -> Self {
        self.correlation_id = correlation_id;
        self
    }
}
/// A span an event happened in: its name and its fields as last recorded.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SpanContext {
    /// The span's name.
    pub name: String,
    /// The span's fields, in the order recorded.
    pub fields: Vec<(String, Value)>,
}

impl SpanContext {
    /// Set `name`: the span's name.
    #[must_use]
    pub fn name(mut self, name: String) -> Self {
        self.name = name;
        self
    }

    /// Set `fields`: the span's fields, in the order recorded.
    #[must_use]
    pub fn fields(mut self, fields: Vec<(String, Value)>) -> Self {
        self.fields = fields;
        self
    }
}
impl SpanContext {
    /// A span named `name`, with no fields.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            fields: Vec::new(),
        }
    }
    /// Add the field `key` with `value`.
    #[must_use]
    pub fn field(mut self, key: impl Into<String>, value: Value) -> Self {
        self.fields.push((key.into(), value));
        self
    }
}
/// Marks an event that reports a span opening or closing rather than
/// something that happened inside one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanEvent {
    /// The span opened.
    Open,
    /// The span closed after this long, from opening to closing.
    Close {
        /// From opening to closing.
        elapsed: std::time::Duration,
    },
}
/// A typed event: a message, fields in order, and the context it happened
/// in, drawn as a log line ([`EventView::Compact`]) or a block
/// ([`EventView::Expanded`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StructuredEvent {
    diagnostics: Vec<crate::diagnostic::Diagnostic>,
    spans: Vec<SpanContext>,
    span_event: Option<SpanEvent>,
    /// The message.
    pub message: Message,
    /// The fields, in the order they were added.
    pub fields: Vec<(String, Value)>,
    /// When, where and how serious.
    pub context: EventContext,
    order: Vec<String>,
    hidden: Vec<String>,
    view: EventView,
    overflow: OverflowPolicy,
}

impl StructuredEvent {
    /// Set `message`: the message.
    #[must_use]
    pub fn message(mut self, message: Message) -> Self {
        self.message = message;
        self
    }

    /// Set `fields`: the span's fields, in the order recorded.
    #[must_use]
    pub fn fields(mut self, fields: Vec<(String, Value)>) -> Self {
        self.fields = fields;
        self
    }
}
impl StructuredEvent {
    /// An event saying `message`, with no fields or context.
    pub fn new(message: Message) -> Self {
        Self {
            diagnostics: Vec::new(),
            spans: Vec::new(),
            span_event: None,
            message,
            fields: Vec::new(),
            context: EventContext::default(),
            order: Vec::new(),
            hidden: Vec::new(),
            view: EventView::Compact,
            overflow: OverflowPolicy::Fold,
        }
    }
    /// Attach `diagnostic`, drawn after the event in the expanded view.
    #[must_use]
    pub fn diagnostic(mut self, diagnostic: crate::diagnostic::Diagnostic) -> Self {
        self.diagnostics.push(diagnostic);
        self
    }
    /// Add the field `key` with `value`, replacing a field of that name.
    #[must_use]
    pub fn field(mut self, key: impl Into<String>, value: Value) -> Self {
        let key = key.into();
        if let Some((_, old)) = self.fields.iter_mut().find(|(name, _)| name == &key) {
            *old = value;
        } else {
            self.fields.push((key, value));
        }
        self
    }
    /// Draw the fields named in `keys` first, in that order.
    #[must_use]
    pub fn field_order(mut self, keys: Vec<String>) -> Self {
        self.order = keys;
        self
    }
    /// Leave out the fields named in `keys` when drawing.
    #[must_use]
    pub fn hide_fields(mut self, keys: Vec<String>) -> Self {
        self.hidden = keys;
        self
    }
    /// Lay the event out as `view`.
    #[must_use]
    pub fn view(mut self, view: EventView) -> Self {
        self.view = view;
        self
    }
    /// Set the event's context.
    #[must_use]
    pub fn context(mut self, context: EventContext) -> Self {
        self.context = context;
        self
    }
    /// How lines wider than the width are handled (default: folded).
    #[must_use]
    pub fn overflow(mut self, overflow: OverflowPolicy) -> Self {
        self.overflow = overflow;
        self
    }
    /// The spans the event happened in, outermost first.
    #[must_use]
    pub fn spans(mut self, spans: Vec<SpanContext>) -> Self {
        self.spans = spans;
        self
    }
    /// Mark the event as a span opening or closing. Its message is the span's
    /// name, its fields the span's, and `spans` its parents.
    #[must_use]
    pub fn span_event(mut self, event: SpanEvent) -> Self {
        self.span_event = Some(event);
        self
    }
    /// The spans the event happened in, outermost first.
    pub fn span_context(&self) -> &[SpanContext] {
        &self.spans
    }
    /// Whether the event reports a span opening or closing.
    pub fn span_marker(&self) -> Option<SpanEvent> {
        self.span_event
    }
}
pub(crate) fn theme_style(console: &Console, key: &str, fallback: &str) -> Style {
    console
        .theme()
        .get(key)
        .cloned()
        .unwrap_or_else(|| Style::parse(fallback).unwrap_or_default())
}
pub(crate) fn flatten(lines: Vec<Vec<Segment>>) -> Vec<Segment> {
    let count = lines.len();
    lines
        .into_iter()
        .enumerate()
        .flat_map(|(i, mut row)| {
            if i + 1 < count {
                row.push(Segment::line());
            }
            row
        })
        .collect()
}
impl Renderable for StructuredEvent {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        if options.max_width == 0 || options.height == Some(0) {
            return Vec::new();
        }
        let mut text = Text::new("");
        if let Some(timestamp) = &self.context.timestamp {
            text.append(&format!("{timestamp} "), None);
        }
        if let Some(severity) = self.context.severity {
            let fallback = match severity {
                Severity::Error | Severity::Fatal => "bold red",
                Severity::Warn => "yellow",
                Severity::Info => "green",
                _ => "dim",
            };
            text.append(
                &format!("{} ", severity.as_str()),
                Some(
                    theme_style(
                        console,
                        &format!("event.severity.{}", severity.as_str()),
                        fallback,
                    )
                    .into(),
                ),
            );
        }
        for (label, value) in [
            ("target", &self.context.target),
            ("module", &self.context.module),
            ("thread", &self.context.thread),
            ("task", &self.context.task),
            ("correlation", &self.context.correlation_id),
        ] {
            if let Some(value) = value {
                text.append(&format!("{label}={value} "), None);
            }
        }
        if let Some(source) = &self.context.source {
            text.append(
                &format!(
                    "{}:{}{} ",
                    source.path,
                    source.line,
                    source.column.map(|c| format!(":{c}")).unwrap_or_default()
                ),
                None,
            );
        }
        let mut message = match &self.message {
            Message::Literal(s) => Text::new(s),
            Message::Markup(s) => Text::from_markup(s).unwrap_or_else(|_| Text::new(s)),
        };
        message.set_base_style(theme_style(console, "event.message", ""));
        text = text.append_text(&message);
        let mut selected = Vec::new();
        for name in &self.order {
            if let Some(index) = self.fields.iter().position(|(k, _)| k == name)
                && !selected.contains(&index)
            {
                selected.push(index);
            }
        }
        for index in 0..self.fields.len() {
            if !selected.contains(&index) {
                selected.push(index);
            }
        }
        for index in selected {
            let (name, value) = &self.fields[index];
            if self.hidden.contains(name) {
                continue;
            }
            text.append(
                if self.view == EventView::Compact {
                    " "
                } else {
                    "\n"
                },
                None,
            );
            text.append(
                &format!("{name}="),
                Some(theme_style(console, "event.field", "cyan").into()),
            );
            text.append(
                &value.format(self.view == EventView::Expanded, 0),
                Some(theme_style(console, "event.value", "").into()),
            );
        }
        let mut lines = fit_segments(
            &text.render(console.theme(), &Style::new()),
            options.max_width,
            self.overflow,
        );
        for diagnostic in &self.diagnostics {
            let mut diagnostic_options = options.clone();
            diagnostic_options.height = None;
            lines.extend(Segment::split_lines(
                &diagnostic.rich_render(console, &diagnostic_options),
            ));
        }
        if let Some(height) = options.height {
            lines.truncate(height);
        }
        flatten(lines)
    }
}
