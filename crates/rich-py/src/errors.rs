//! Rich's exception classes (`rich.errors`, plus `rich.console.CaptureError`
//! and `rich.theme.ThemeStackError`), with upstream's hierarchy, and
//! `RichError`, the base every exception `rs_rich` defines shares.
//!
//! Owner: the foundation. Other areas raise these with `ErrorName::new_err`;
//! an area that needs a new Rich exception adds it here (one line each).
//!
//! # The exception contract (#965 item 10)
//!
//! - **One base.** Every class `rs_rich` defines derives from [`RichError`]
//!   (itself an `Exception`), so `except RichError` catches any of them.
//!   Rich's own classes gain it as an extra base: `except ConsoleError` and
//!   Rich's order of bases still work. The two `ValueError`s
//!   (`HighlighterChoiceError`, `TuiSheetError`) derive from both
//!   ([`value_error_class`]).
//! - **`kind`.** An exception that wraps a Rust error enum carries a stable
//!   `kind` string ([`kinded`]); `docs/python/errors.md` lists the values.
//!   A minor release may add values, and `"other"` names a case not named
//!   yet.
//! - **Causes and notes.** `__cause__` is only ever a real Python exception
//!   (a failed callback, or `OSError` for an I/O error, [`os_error`]). A
//!   Rust error's `source()` chain goes into `__notes__`, one note per level
//!   ([`with_source_notes`]); the message stays the top level's `Display`.
//! - **Messages of the port's own exceptions** ([`port`], [`kinded`]) show
//!   terminal and bidi controls as visible escapes, since they quote input
//!   (a DOT identifier, a Mermaid label) and Python prints them to the
//!   terminal as they are. The raw text stays in typed attributes where one
//!   exists (`construct`, `line`). Rich's own classes keep Rich's messages.
//! - **A panic** (`pyo3_runtime.PanicException`) is never part of the
//!   contract: one that Python input can reach is a bug.

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple, PyType};

create_exception!(
    _native,
    RichError,
    PyException,
    "The base of every exception rs_rich defines (Rich's own included)."
);
create_exception!(_native, ConsoleError, RichError);
create_exception!(_native, StyleError, RichError);
create_exception!(_native, StyleSyntaxError, ConsoleError);
create_exception!(_native, MissingStyle, StyleError);
create_exception!(_native, StyleStackError, ConsoleError);
create_exception!(_native, NotRenderableError, ConsoleError);
create_exception!(_native, MarkupError, ConsoleError);
create_exception!(_native, LiveError, ConsoleError);
create_exception!(_native, NoAltScreen, ConsoleError);
create_exception!(_native, CaptureError, RichError);
create_exception!(_native, ThemeStackError, RichError);

/// Text from the port's own crates for an exception message: terminal
/// controls (C0, C1, ESC) and bidi controls shown as visible escapes.
pub(crate) fn port_message(message: impl std::fmt::Display) -> String {
    rich_ext::sanitize::sanitize_terminal_and_bidi_controls(&message.to_string())
}

/// One of the port's own exceptions, its message made safe to print
/// ([`port_message`]).
pub(crate) fn port<E: pyo3::PyTypeInfo>(message: impl std::fmt::Display) -> PyErr {
    PyErr::new::<E, _>(port_message(message))
}

/// One of the port's exceptions with a machine-readable `kind` attribute,
/// its message made safe to print ([`port_message`]).
pub(crate) fn kinded<E: pyo3::PyTypeInfo>(
    py: Python<'_>,
    message: impl std::fmt::Display,
    kind: &str,
) -> PyErr {
    let error = PyErr::from_type(py.get_type::<E>(), port_message(message));
    // Setting an attribute on a fresh exception instance cannot fail.
    let _ = error.value(py).setattr("kind", kind);
    error
}

/// `error` with each level of `source`'s `source()` chain added as a note
/// (`BaseException.add_note`), outermost first. `source` itself is the
/// message, so it is not repeated.
pub(crate) fn with_source_notes(
    py: Python<'_>,
    error: PyErr,
    source: &(dyn std::error::Error + 'static),
) -> PyErr {
    let mut level = source.source();
    while let Some(cause) = level {
        // `add_note` exists on every supported Python (3.11+); a failure
        // would only lose a note.
        let _ = error
            .value(py)
            .call_method1("add_note", (port_message(cause),));
        level = cause.source();
    }
    error
}

/// A Python `OSError` (`FileNotFoundError`, ...) for an I/O error, with
/// `errno`, `strerror` and `filename` as Python's own `open` sets them, to
/// be a port exception's `__cause__`.
pub(crate) fn os_error(py: Python<'_>, error: &std::io::Error, filename: Option<&str>) -> PyErr {
    let Some(code) = error.raw_os_error() else {
        return PyErr::from(std::io::Error::new(error.kind(), error.to_string()));
    };
    let raised = (|| {
        let class = PyErr::from(std::io::Error::from(error.kind())).get_type(py);
        let strerror = py.import("os")?.call_method1("strerror", (code,))?;
        let value = match filename {
            Some(filename) => class.call1((code, strerror, filename))?,
            None => class.call1((code, strerror))?,
        };
        Ok::<_, PyErr>(PyErr::from_value(value))
    })();
    raised.unwrap_or_else(|failure| failure)
}

/// A class deriving from both [`RichError`] and `ValueError`, for the two
/// port exceptions that are `ValueError`s. PyO3's `create_exception!` takes
/// one base, so these are made with `type(name, bases, dict)` at import and
/// raised through `import_exception!(rs_rich._native, Name)`.
pub(crate) fn value_error_class<'py>(
    py: Python<'py>,
    name: &str,
    doc: &str,
) -> PyResult<Bound<'py, PyType>> {
    let bases = PyTuple::new(
        py,
        [py.get_type::<RichError>(), py.get_type::<PyValueError>()],
    )?;
    let namespace = PyDict::new(py);
    namespace.set_item("__doc__", doc)?;
    namespace.set_item("__module__", "_native")?;
    Ok(py
        .get_type::<PyType>()
        .call1((name, bases, namespace))?
        .cast_into::<PyType>()?)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("RichError", py.get_type::<RichError>())?;
    m.add("ConsoleError", py.get_type::<ConsoleError>())?;
    m.add("StyleError", py.get_type::<StyleError>())?;
    m.add("StyleSyntaxError", py.get_type::<StyleSyntaxError>())?;
    m.add("MissingStyle", py.get_type::<MissingStyle>())?;
    m.add("StyleStackError", py.get_type::<StyleStackError>())?;
    m.add("NotRenderableError", py.get_type::<NotRenderableError>())?;
    m.add("MarkupError", py.get_type::<MarkupError>())?;
    m.add("LiveError", py.get_type::<LiveError>())?;
    m.add("NoAltScreen", py.get_type::<NoAltScreen>())?;
    m.add("CaptureError", py.get_type::<CaptureError>())?;
    m.add("ThemeStackError", py.get_type::<ThemeStackError>())?;
    Ok(())
}
