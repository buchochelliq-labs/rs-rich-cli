//! Rich modules that are only functions over core: `rich.cells`,
//! `rich.filesize`, `rich.ansi` and `rich.protocol`'s `is_renderable`
//! (#965 item 4: the commonly imported modules the package lacked).
//!
//! Owner: the foundation. Their Python modules (`rs_rich.cells`,
//! `rs_rich.filesize`, `rs_rich.ansi`, `rs_rich.protocol`) re-export these
//! under Rich's names.

use pyo3::exceptions::{PyNotImplementedError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyString;

use crate::text::Text;

/// Core measures with the table `UNICODE_VERSION` picks, as Rich's
/// `unicode_version="auto"` does; another version is not available.
fn check_unicode_version(unicode_version: &str) -> PyResult<()> {
    if unicode_version == "auto" {
        Ok(())
    } else {
        Err(PyNotImplementedError::new_err(
            "rs_rich measures with unicode_version='auto' only (set UNICODE_VERSION to choose the table)",
        ))
    }
}

/// The character index of each byte offset in `offsets` (sorted).
fn char_indices(text: &str, offsets: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(offsets.len());
    let mut chars = 0;
    let mut bytes = 0;
    let mut iter = text.chars();
    for &offset in offsets {
        while bytes < offset {
            let Some(c) = iter.next() else { break };
            bytes += c.len_utf8();
            chars += 1;
        }
        out.push(chars);
    }
    out
}

/// `rich.cells.cell_len`: the cells `text` takes in a terminal.
#[pyfunction]
#[pyo3(signature = (text, unicode_version="auto"))]
fn cell_len(text: &str, unicode_version: &str) -> PyResult<usize> {
    check_unicode_version(unicode_version)?;
    Ok(rich::cells::cell_len(text))
}

/// A grapheme's `(start, end, width)`: Rich's `CellSpan`.
type CellSpan = (usize, usize, usize);

/// `rich.cells.split_graphemes`: `(start, end, width)` for each grapheme,
/// in characters, and the total width.
#[pyfunction]
#[pyo3(signature = (text, unicode_version="auto"))]
fn split_graphemes(text: &str, unicode_version: &str) -> PyResult<(Vec<CellSpan>, usize)> {
    check_unicode_version(unicode_version)?;
    let (spans, total) = rich::cells::split_graphemes(text);
    let mut offsets: Vec<usize> = spans.iter().flat_map(|&(s, e, _)| [s, e]).collect();
    offsets.sort_unstable();
    offsets.dedup();
    let chars = char_indices(text, &offsets);
    let at = |byte: usize| chars[offsets.binary_search(&byte).expect("collected above")];
    Ok((
        spans
            .into_iter()
            .map(|(start, end, width)| (at(start), at(end), width))
            .collect(),
        total,
    ))
}

/// `rich.cells.split_text`: `text` split at `cell_position` cells.
#[pyfunction]
#[pyo3(signature = (text, cell_position, unicode_version="auto"))]
fn split_text(
    text: &str,
    cell_position: usize,
    unicode_version: &str,
) -> PyResult<(String, String)> {
    check_unicode_version(unicode_version)?;
    Ok(rich::cells::split_text(text, cell_position))
}

/// `rich.cells.set_cell_size`: `text` cropped or padded to `total` cells.
#[pyfunction]
#[pyo3(signature = (text, total, unicode_version="auto"))]
fn set_cell_size(text: &str, total: usize, unicode_version: &str) -> PyResult<String> {
    check_unicode_version(unicode_version)?;
    if total > crate::limits::MAX_CONSOLE_WIDTH * 256 {
        return Err(pyo3::exceptions::PyMemoryError::new_err(
            "set_cell_size: total is too large",
        ));
    }
    Ok(rich::cells::set_cell_size(text, total))
}

/// `rich.cells.chop_cells`: `text` in lines of at most `width` cells.
#[pyfunction]
#[pyo3(signature = (text, width, unicode_version="auto"))]
fn chop_cells(text: &str, width: usize, unicode_version: &str) -> PyResult<Vec<String>> {
    check_unicode_version(unicode_version)?;
    Ok(rich::cells::chop_cells(text, width))
}

/// `rich.filesize.decimal`: `size` bytes in SI units (`1.5 kB`).
#[pyfunction]
#[pyo3(signature = (size, *, precision=1, separator=" "))]
fn filesize_decimal(size: i64, precision: usize, separator: &str) -> PyResult<String> {
    if precision > 100 {
        return Err(PyValueError::new_err("precision must be at most 100"));
    }
    Ok(match u64::try_from(size) {
        Ok(size) => rich::filesize::decimal_with(size, precision, separator),
        Err(_) => rich::filesize::decimal_signed(size),
    })
}

/// `rich.filesize.pick_unit_and_suffix`: the largest unit (`base**i`)
/// `size` reaches, and its suffix.
#[pyfunction]
fn filesize_pick_unit_and_suffix(
    size: i64,
    suffixes: Vec<String>,
    base: u64,
) -> PyResult<(u64, String)> {
    if suffixes.is_empty() {
        return Err(PyValueError::new_err("suffixes is empty"));
    }
    if base < 2 {
        return Err(PyValueError::new_err("base must be at least 2"));
    }
    let names: Vec<&str> = suffixes.iter().map(String::as_str).collect();
    let (unit, suffix) = rich::filesize::pick_unit_and_suffix_signed(size, &names, base);
    Ok((unit, suffix.to_string()))
}

/// `rich.ansi.AnsiDecoder`: ANSI escape codes to styled `Text`, one line
/// at a time; a style set on one line carries on to the next.
#[pyclass(name = "AnsiDecoder", module = "rs_rich.ansi")]
pub(crate) struct AnsiDecoder {
    inner: rich::AnsiDecoder,
}

#[pymethods]
impl AnsiDecoder {
    #[new]
    fn new() -> Self {
        AnsiDecoder {
            inner: rich::AnsiDecoder::new(),
        }
    }

    /// One `Text` per line of `terminal_text`.
    fn decode(&mut self, terminal_text: &str) -> Vec<Text> {
        self.inner
            .decode(terminal_text)
            .into_iter()
            .map(Text::from_core)
            .collect()
    }

    /// One line containing ANSI codes, as `Text`.
    fn decode_line(&mut self, line: &str) -> Text {
        Text::from_core(self.inner.decode_line(line))
    }
}

/// `rich.protocol.is_renderable`'s native half: whether `value` is one of
/// the bindings' renderable classes (which have no `__rich_console__`).
#[pyfunction]
fn _is_native_renderable(value: &Bound<'_, PyAny>) -> bool {
    value.is_instance_of::<PyString>() || crate::renderable::is_registered(value)
}

/// `rich.abc.RichRenderable`'s native half: whether `class` is one of the
/// bindings' renderable classes.
#[pyfunction]
fn _is_native_renderable_class(cls: &Bound<'_, pyo3::types::PyType>) -> bool {
    crate::renderable::is_registered_class(cls)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(cell_len, m)?)?;
    m.add_function(wrap_pyfunction!(split_graphemes, m)?)?;
    m.add_function(wrap_pyfunction!(split_text, m)?)?;
    m.add_function(wrap_pyfunction!(set_cell_size, m)?)?;
    m.add_function(wrap_pyfunction!(chop_cells, m)?)?;
    m.add_function(wrap_pyfunction!(filesize_decimal, m)?)?;
    m.add_function(wrap_pyfunction!(filesize_pick_unit_and_suffix, m)?)?;
    m.add_function(wrap_pyfunction!(_is_native_renderable, m)?)?;
    m.add_function(wrap_pyfunction!(_is_native_renderable_class, m)?)?;
    m.add_class::<AnsiDecoder>()?;
    Ok(())
}
