//! The component classes of `rs_rich.interact` and their items, each a
//! configuration built into a fresh `rich_interact` component per run (see
//! the parent module), and [`drive`], which runs any of them.

use std::sync::Arc;
use std::time::Duration;

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use rich::Renderable;
use rich_interact::item::{Item as CoreItem, Preview};
use rich_interact::keymap::Keymap;
use rich_interact::{
    Answers, Choice as CoreChoice, Component, Confirm as CoreConfirm, Context, Event as CoreEvent,
    Flow, Form as CoreForm, FormValue as Value, Input as CoreInput, Key, MultiSelect as CoreMulti,
    Pager as CorePager, PreviewLayout, Select as CoreSelect, Suggestion, View,
};

use super::compose::{self, Node};
use super::{Build, Mode, Record, execute, iterable, record};
use crate::renderable::{self, PyRenderable};

type Shared = Arc<dyn Renderable>;

pub(super) fn preview_layout(name: &str) -> PyResult<PreviewLayout> {
    Ok(match name {
        "auto" => PreviewLayout::Auto,
        "right" => PreviewLayout::Right,
        "below" => PreviewLayout::Below,
        "hidden" => PreviewLayout::Hidden,
        other => {
            return Err(PyValueError::new_err(format!(
                "invalid preview {other:?}; expected auto, right, below or hidden"
            )));
        }
    })
}

fn key(name: &str) -> PyResult<Key> {
    Key::parse(name).ok_or_else(|| PyValueError::new_err(format!("unknown key name {name:?}")))
}

fn one_char(value: &str, what: &str) -> PyResult<char> {
    let mut chars = value.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(PyValueError::new_err(format!(
            "{what} must be one character, got {value:?}"
        ))),
    }
}

/// A renderable argument, rendered when the component renders.
fn shared(value: &Bound<'_, PyAny>) -> Shared {
    PyRenderable::shared(value.clone().unbind(), None)
}

// ---------------------------------------------------------------------------
// Items

/// `Action(id, label, key)`: something done to an item, bound to a key; the
/// key picks the item and the outcome's `action` is `id`.
#[pyclass(
    name = "Action",
    module = "rs_rich.interact",
    frozen,
    skip_from_py_object
)]
#[derive(Clone)]
pub(crate) struct Action {
    #[pyo3(get)]
    id: String,
    #[pyo3(get)]
    label: String,
    #[pyo3(get)]
    key: String,
    parsed: Key,
}

#[pymethods]
impl Action {
    #[new]
    fn new(id: String, label: String, key: String) -> PyResult<Self> {
        let parsed = self::key(&key)?;
        Ok(Action {
            id,
            label,
            key,
            parsed,
        })
    }

    fn __repr__(&self) -> String {
        format!("Action({:?}, {:?}, {:?})", self.id, self.label, self.key)
    }
}

/// `Item(value, label=None, *, description=None, preview=None,
/// metadata=None, keywords=(), actions=())`: one choosable thing. `value`
/// is any Python object (returned when chosen); `label` defaults to
/// `str(value)`. `preview` is console markup (a `str`) or any renderable.
#[pyclass(name = "Item", module = "rs_rich.interact", frozen)]
pub(crate) struct Item {
    pub(super) value: Py<PyAny>,
    #[pyo3(get)]
    label: String,
    #[pyo3(get)]
    description: Option<String>,
    #[pyo3(get)]
    metadata: Vec<(String, String)>,
    preview: Option<Py<PyAny>>,
    #[pyo3(get)]
    keywords: Vec<String>,
    actions: Vec<Action>,
}

#[pymethods]
impl Item {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.value)?;
        if let Some(preview) = &self.preview {
            visit.call(preview)?;
        }
        Ok(())
    }

    #[new]
    #[pyo3(signature = (value, label=None, *, description=None, preview=None, metadata=None, keywords=None, actions=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        value: &Bound<'_, PyAny>,
        label: Option<String>,
        description: Option<String>,
        preview: Option<&Bound<'_, PyAny>>,
        metadata: Option<&Bound<'_, PyAny>>,
        keywords: Option<&Bound<'_, PyAny>>,
        actions: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let keywords: Vec<String> = match keywords.filter(|k| !k.is_none()) {
            Some(keywords) => iterable(keywords, "keywords")?,
            None => Vec::new(),
        };
        let actions: Vec<Action> = match actions.filter(|a| !a.is_none()) {
            Some(actions) => actions
                .try_iter()?
                .map(|action| Ok(action?.cast::<Action>()?.get().clone()))
                .collect::<PyResult<_>>()?,
            None => Vec::new(),
        };
        let label = match label {
            Some(label) => label,
            None => value.str()?.to_cow()?.into_owned(),
        };
        let metadata = match metadata {
            Some(metadata) if !metadata.is_none() => crate::ext::common::pairs(metadata)?
                .into_iter()
                .map(|(key, value)| Ok((key, value.str()?.to_cow()?.into_owned())))
                .collect::<PyResult<Vec<_>>>()?,
            _ => Vec::new(),
        };
        Ok(Item {
            value: value.clone().unbind(),
            label,
            description,
            metadata,
            preview: preview.filter(|p| !p.is_none()).map(|p| p.clone().unbind()),
            keywords,
            actions,
        })
    }

    #[getter]
    fn value(&self, py: Python<'_>) -> Py<PyAny> {
        self.value.clone_ref(py)
    }

    #[getter]
    fn preview(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.preview.as_ref().map(|p| p.clone_ref(py))
    }

    #[getter]
    fn actions(&self) -> Vec<Action> {
        self.actions.clone()
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Item({}, {:?})",
            self.value.bind(py).repr()?,
            self.label
        ))
    }
}

impl Item {
    /// The Rust item, its value the index `index`.
    fn core(&self, py: Python<'_>, index: usize) -> PyResult<CoreItem<usize>> {
        let mut item = CoreItem::new(index, self.label.clone());
        if let Some(description) = &self.description {
            item = item.description(description.clone());
        }
        for (key, value) in &self.metadata {
            item = item.meta(key.clone(), value.clone());
        }
        for keyword in &self.keywords {
            item = item.keyword(keyword.clone());
        }
        for action in &self.actions {
            item = item.action(rich_interact::item::Action::new(
                action.id.clone(),
                action.label.clone(),
                action.parsed,
            ));
        }
        if let Some(preview) = &self.preview {
            let preview = preview.bind(py);
            item = item.preview(match preview.cast::<PyString>() {
                Ok(markup) => Preview::Markup(markup.to_cow()?.into_owned()),
                Err(_) => Preview::Renderable(shared(preview)),
            });
        }
        Ok(item)
    }
}

/// The items of a picker: `Item`s, or any objects (labelled with `str`).
pub(super) fn items(py: Python<'_>, values: &Bound<'_, PyAny>) -> PyResult<Vec<Py<Item>>> {
    if values.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err(
            "items must be an iterable of items, not a str",
        ));
    }
    values
        .try_iter()?
        .map(|value| {
            let value = value?;
            if let Ok(item) = value.cast::<Item>() {
                return Ok(item.clone().unbind());
            }
            let label = value.str()?.to_cow()?.into_owned();
            Py::new(
                py,
                Item {
                    value: value.unbind(),
                    label,
                    description: None,
                    metadata: Vec::new(),
                    preview: None,
                    keywords: Vec::new(),
                    actions: Vec::new(),
                },
            )
        })
        .collect()
}

pub(super) fn core_items(py: Python<'_>, items: &[Py<Item>]) -> PyResult<Vec<CoreItem<usize>>> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| item.get().core(py, index))
        .collect()
}

pub(super) fn item_values<'py>(
    py: Python<'py>,
    items: &[Py<Item>],
) -> PyResult<Bound<'py, PyList>> {
    PyList::new(py, items.iter().map(|item| item.get().value.clone_ref(py)))
}

// ---------------------------------------------------------------------------
// Select and MultiSelect

/// `Select(prompt, items, *, default=None, query="", height=10,
/// preview="auto", preview_height=10)`: a fuzzy single choice. Typing
/// filters, the arrows move, Enter returns the focused item's value.
/// `default` is an item index: focused first, and the answer without a
/// terminal when the fallback is `"default"`.
#[pyclass(name = "Select", module = "rs_rich.interact", frozen)]
pub(crate) struct Select {
    #[pyo3(get)]
    prompt: String,
    items: Vec<Py<Item>>,
    #[pyo3(get)]
    default: Option<usize>,
    #[pyo3(get)]
    query: String,
    #[pyo3(get)]
    height: usize,
    preview: PreviewLayout,
    #[pyo3(get)]
    preview_height: usize,
}

struct SelectBuild {
    prompt: String,
    items: Vec<CoreItem<usize>>,
    default: Option<usize>,
    query: String,
    height: usize,
    preview: PreviewLayout,
    preview_height: usize,
}

impl Build for SelectBuild {
    type C = CoreSelect<usize>;

    fn build(self) -> CoreSelect<usize> {
        let mut select = CoreSelect::new(self.prompt, self.items)
            .height(self.height)
            .preview(self.preview)
            .preview_height(self.preview_height);
        if !self.query.is_empty() {
            select = select.query(self.query);
        }
        if let Some(default) = self.default {
            select = select.default(default);
        }
        select
    }

    fn action(component: &CoreSelect<usize>) -> Option<String> {
        component.action().map(str::to_string)
    }
}

#[pymethods]
impl Select {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        for item in &self.items {
            visit.call(item)?;
        }
        Ok(())
    }

    #[new]
    #[pyo3(signature = (prompt, items, *, default=None, query=String::new(), height=10, preview="auto", preview_height=10))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        prompt: String,
        items: &Bound<'_, PyAny>,
        default: Option<usize>,
        query: String,
        height: usize,
        preview: &str,
        preview_height: usize,
    ) -> PyResult<Self> {
        let items = self::items(py, items)?;
        if let Some(index) = default
            && index >= items.len()
        {
            return Err(PyValueError::new_err(format!(
                "default {index} is out of range for {} items",
                items.len()
            )));
        }
        Ok(Select {
            prompt,
            items,
            default,
            query,
            height,
            preview: preview_layout(preview)?,
            preview_height,
        })
    }

    #[getter]
    fn items(&self, py: Python<'_>) -> Vec<Py<Item>> {
        self.items.iter().map(|item| item.clone_ref(py)).collect()
    }

    /// The items' values, in order.
    #[getter]
    fn values<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        item_values(py, &self.items)
    }

    /// `ask(**options)`: `rs_rich.interact.ask(self, **options)`.
    #[pyo3(signature = (**options))]
    fn ask(slf: &Bound<'_, Self>, options: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        super::interact_ask(slf.py(), slf.as_any(), options)
    }

    /// `headless(script=None, *, width=80, height=24)`:
    /// `rs_rich.interact.headless(self, ...)`.
    #[pyo3(signature = (script=None, *, width=80, height=24))]
    fn headless(
        slf: &Bound<'_, Self>,
        script: Option<&Bound<'_, PyAny>>,
        width: u16,
        height: u16,
    ) -> PyResult<Record> {
        super::interact_headless(slf.py(), slf.as_any(), script, width, height)
    }
}

impl Select {
    fn prepare(&self, py: Python<'_>) -> PyResult<SelectBuild> {
        Ok(SelectBuild {
            prompt: self.prompt.clone(),
            items: core_items(py, &self.items)?,
            default: self.default,
            query: self.query.clone(),
            height: self.height,
            preview: self.preview,
            preview_height: self.preview_height,
        })
    }
}

/// `MultiSelect(prompt, items, *, marked=(), query="", height=10,
/// preview="auto")`: a fuzzy multiple choice. Tab marks (Shift+Tab marks
/// and moves up, Ctrl+A marks every match); Enter returns the marked
/// values in list order, or the focused one when none is marked. `marked`
/// (item indices) start marked, and are the answer without a terminal
/// when the fallback is `"default"`.
#[pyclass(name = "MultiSelect", module = "rs_rich.interact", frozen)]
pub(crate) struct MultiSelect {
    #[pyo3(get)]
    prompt: String,
    items: Vec<Py<Item>>,
    #[pyo3(get)]
    marked: Vec<usize>,
    #[pyo3(get)]
    query: String,
    #[pyo3(get)]
    height: usize,
    preview: PreviewLayout,
}

struct MultiBuild {
    prompt: String,
    items: Vec<CoreItem<usize>>,
    marked: Vec<usize>,
    query: String,
    height: usize,
    preview: PreviewLayout,
}

impl Build for MultiBuild {
    type C = CoreMulti<usize>;

    fn build(self) -> CoreMulti<usize> {
        let mut select = CoreMulti::new(self.prompt, self.items)
            .height(self.height)
            .preview(self.preview)
            .marked(self.marked);
        if !self.query.is_empty() {
            select = select.query(self.query);
        }
        select
    }

    fn action(component: &CoreMulti<usize>) -> Option<String> {
        component.action().map(str::to_string)
    }
}

#[pymethods]
impl MultiSelect {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        for item in &self.items {
            visit.call(item)?;
        }
        Ok(())
    }

    #[new]
    #[pyo3(signature = (prompt, items, *, marked=None, query=String::new(), height=10, preview="auto"))]
    fn new(
        py: Python<'_>,
        prompt: String,
        items: &Bound<'_, PyAny>,
        marked: Option<&Bound<'_, PyAny>>,
        query: String,
        height: usize,
        preview: &str,
    ) -> PyResult<Self> {
        let items = self::items(py, items)?;
        let marked: Vec<usize> = match marked.filter(|m| !m.is_none()) {
            Some(marked) => iterable(marked, "marked")?,
            None => Vec::new(),
        };
        if let Some(index) = marked.iter().find(|&&index| index >= items.len()) {
            return Err(PyValueError::new_err(format!(
                "marked index {index} is out of range for {} items",
                items.len()
            )));
        }
        Ok(MultiSelect {
            prompt,
            items,
            marked,
            query,
            height,
            preview: preview_layout(preview)?,
        })
    }

    #[getter]
    fn items(&self, py: Python<'_>) -> Vec<Py<Item>> {
        self.items.iter().map(|item| item.clone_ref(py)).collect()
    }

    #[getter]
    fn values<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        item_values(py, &self.items)
    }

    #[pyo3(signature = (**options))]
    fn ask(slf: &Bound<'_, Self>, options: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        super::interact_ask(slf.py(), slf.as_any(), options)
    }

    #[pyo3(signature = (script=None, *, width=80, height=24))]
    fn headless(
        slf: &Bound<'_, Self>,
        script: Option<&Bound<'_, PyAny>>,
        width: u16,
        height: u16,
    ) -> PyResult<Record> {
        super::interact_headless(slf.py(), slf.as_any(), script, width, height)
    }
}

impl MultiSelect {
    fn prepare(&self, py: Python<'_>) -> PyResult<MultiBuild> {
        Ok(MultiBuild {
            prompt: self.prompt.clone(),
            items: core_items(py, &self.items)?,
            marked: self.marked.clone(),
            query: self.query.clone(),
            height: self.height,
            preview: self.preview,
        })
    }
}

// ---------------------------------------------------------------------------
// Input

/// A validator's verdict on `text`: `None` or `True` passes, `False` fails,
/// a `str` is the message, and a raised `ValueError` is its message. Any
/// other exception is raised from the run.
fn validate(validator: &Py<PyAny>, text: &str) -> Result<(), String> {
    Python::attach(|py| match validator.bind(py).call1((text,)) {
        Ok(verdict) => {
            if verdict.is_none() {
                return Ok(());
            }
            if let Ok(message) = verdict.cast::<PyString>() {
                return Err(message.to_string());
            }
            match verdict.is_truthy() {
                Ok(true) => Ok(()),
                Ok(false) => Err("invalid value".to_string()),
                Err(error) => {
                    let message = error.to_string();
                    renderable::report_error(py, error);
                    Err(message)
                }
            }
        }
        Err(error) if error.is_instance_of::<PyValueError>(py) => Err(error
            .value(py)
            .str()
            .map_or_else(|_| "invalid value".to_string(), |s| s.to_string())),
        Err(error) => {
            let message = error.to_string();
            renderable::report_error(py, error);
            Err(message)
        }
    })
}

/// `Input(prompt, *, value="", placeholder=None, default=None, help=None,
/// password=False, mask=None, validate=None, history=(), suggestions=(),
/// limit=5)`: one line of text with shell-like editing. `password=True`
/// masks what is typed with `•` (`mask` picks another character).
/// `validate(text)` returns `None`/`True` to accept, or a message (or
/// `False`, or raises `ValueError`) to refuse. `suggestions` are `str`s or
/// `(value, description)` pairs, filtered as you type; Tab accepts one.
#[pyclass(name = "Input", module = "rs_rich.interact", frozen)]
pub(crate) struct Input {
    #[pyo3(get)]
    prompt: String,
    #[pyo3(get)]
    value: String,
    #[pyo3(get)]
    placeholder: Option<String>,
    #[pyo3(get)]
    default: Option<String>,
    #[pyo3(get)]
    help: Option<String>,
    mask: Option<char>,
    validator: Option<Py<PyAny>>,
    #[pyo3(get)]
    history: Vec<String>,
    suggestions: Vec<(String, Option<String>)>,
    #[pyo3(get)]
    limit: usize,
}

struct InputBuild {
    prompt: String,
    value: String,
    placeholder: Option<String>,
    default: Option<String>,
    help: Option<String>,
    mask: Option<char>,
    validator: Option<Py<PyAny>>,
    history: Vec<String>,
    suggestions: Vec<(String, Option<String>)>,
    limit: usize,
}

impl InputBuild {
    fn input(self) -> CoreInput {
        let mut input = CoreInput::new(self.prompt).limit(self.limit);
        if let Some(mask) = self.mask {
            input = input.mask(mask);
        }
        if !self.value.is_empty() {
            input = input.value(self.value);
        }
        if let Some(placeholder) = self.placeholder {
            input = input.placeholder(placeholder);
        }
        if let Some(default) = self.default {
            input = input.default(default);
        }
        if let Some(help) = self.help {
            input = input.help(help);
        }
        if let Some(validator) = self.validator {
            input = input.validate(move |text| validate(&validator, text));
        }
        if !self.history.is_empty() {
            input = input.history(self.history);
        }
        if !self.suggestions.is_empty() {
            input = input.suggestions(self.suggestions.into_iter().map(|(value, description)| {
                let suggestion = Suggestion::new(value);
                match description {
                    Some(description) => suggestion.description(description),
                    None => suggestion,
                }
            }));
        }
        input
    }
}

impl Build for InputBuild {
    type C = CoreInput;

    fn build(self) -> CoreInput {
        self.input()
    }
}

fn suggestions(value: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Option<String>)>> {
    if value.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err(
            "suggestions must be an iterable, not a str",
        ));
    }
    value
        .try_iter()?
        .map(|entry| {
            let entry = entry?;
            if let Ok(text) = entry.cast::<PyString>() {
                return Ok((text.to_cow()?.into_owned(), None));
            }
            let (value, description): (String, Option<String>) = entry.extract()?;
            Ok((value, description))
        })
        .collect()
}

impl Input {
    /// Builds an `Input`; `masked` is Python's `password=`, kept under another
    /// name so the `Form` fields that set it are not read as a literal password.
    #[allow(clippy::too_many_arguments)]
    fn build(
        prompt: String,
        value: String,
        placeholder: Option<String>,
        default: Option<String>,
        help: Option<String>,
        masked: bool,
        mask: Option<&str>,
        validate: Option<&Bound<'_, PyAny>>,
        history: Option<&Bound<'_, PyAny>>,
        suggestions: Option<&Bound<'_, PyAny>>,
        limit: usize,
    ) -> PyResult<Self> {
        let history: Vec<String> = match history.filter(|h| !h.is_none()) {
            Some(history) => iterable(history, "history")?,
            None => Vec::new(),
        };
        let mask = match mask {
            Some(mask) => Some(one_char(mask, "mask")?),
            None if masked => Some('•'),
            None => None,
        };
        let validator = match validate.filter(|v| !v.is_none()) {
            Some(validator) if !validator.is_callable() => {
                return Err(PyTypeError::new_err("validate must be callable"));
            }
            other => other.map(|v| v.clone().unbind()),
        };
        Ok(Input {
            prompt,
            value,
            placeholder,
            default,
            help,
            mask,
            validator,
            history,
            suggestions: match suggestions.filter(|s| !s.is_none()) {
                Some(suggestions) => self::suggestions(suggestions)?,
                None => Vec::new(),
            },
            limit,
        })
    }
}

#[pymethods]
impl Input {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        if let Some(validator) = &self.validator {
            visit.call(validator)?;
        }
        Ok(())
    }

    #[new]
    #[pyo3(signature = (
        prompt, *, value=String::new(), placeholder=None, default=None, help=None, password=false,
        mask=None, validate=None, history=None, suggestions=None, limit=5
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        prompt: String,
        value: String,
        placeholder: Option<String>,
        default: Option<String>,
        help: Option<String>,
        password: bool,
        mask: Option<&str>,
        validate: Option<&Bound<'_, PyAny>>,
        history: Option<&Bound<'_, PyAny>>,
        suggestions: Option<&Bound<'_, PyAny>>,
        limit: usize,
    ) -> PyResult<Self> {
        Input::build(
            prompt,
            value,
            placeholder,
            default,
            help,
            password,
            mask,
            validate,
            history,
            suggestions,
            limit,
        )
    }

    /// Whether what is typed is masked.
    #[getter]
    fn password(&self) -> bool {
        self.mask.is_some()
    }

    #[getter]
    fn mask(&self) -> Option<String> {
        self.mask.map(String::from)
    }

    #[getter]
    fn suggestions(&self) -> Vec<(String, Option<String>)> {
        self.suggestions.clone()
    }

    #[pyo3(signature = (**options))]
    fn ask(slf: &Bound<'_, Self>, options: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        super::interact_ask(slf.py(), slf.as_any(), options)
    }

    #[pyo3(signature = (script=None, *, width=80, height=24))]
    fn headless(
        slf: &Bound<'_, Self>,
        script: Option<&Bound<'_, PyAny>>,
        width: u16,
        height: u16,
    ) -> PyResult<Record> {
        super::interact_headless(slf.py(), slf.as_any(), script, width, height)
    }
}

impl Input {
    fn prepare(&self, py: Python<'_>) -> InputBuild {
        InputBuild {
            prompt: self.prompt.clone(),
            value: self.value.clone(),
            placeholder: self.placeholder.clone(),
            default: self.default.clone(),
            help: self.help.clone(),
            mask: self.mask,
            validator: self.validator.as_ref().map(|v| v.clone_ref(py)),
            history: self.history.clone(),
            suggestions: self.suggestions.clone(),
            limit: self.limit,
        }
    }
}

// ---------------------------------------------------------------------------
// Confirm

/// `Choice(id, label, key)`: one answer of a `Confirm`; `key` (one
/// character) picks it directly.
#[pyclass(
    name = "Choice",
    module = "rs_rich.interact",
    frozen,
    skip_from_py_object
)]
#[derive(Clone)]
pub(crate) struct Choice {
    #[pyo3(get)]
    id: String,
    #[pyo3(get)]
    label: String,
    key: char,
}

#[pymethods]
impl Choice {
    #[new]
    fn new(id: String, label: String, key: &str) -> PyResult<Self> {
        Ok(Choice {
            id,
            label,
            key: one_char(key, "a choice's key")?,
        })
    }

    #[getter]
    fn key(&self) -> String {
        self.key.to_string()
    }

    fn __repr__(&self) -> String {
        format!("Choice({:?}, {:?}, {:?})", self.id, self.label, self.key)
    }
}

/// `Confirm(title="Are you sure?", *, body=None, warnings=(), choices=None,
/// default=None, body_height=None)`: a question with an optional body
/// (a renderable or a list of them, scrollable), warnings under it, and
/// choices (default: `Choice("yes", "Yes", "y")` and `Choice("no", "No",
/// "n")`). The answer is the chosen choice's `id`. `default` (an id) is
/// focused first, and the answer without a terminal when the fallback is
/// `"default"`.
#[pyclass(name = "Confirm", module = "rs_rich.interact", frozen)]
pub(crate) struct Confirm {
    #[pyo3(get)]
    title: String,
    body: Vec<Py<PyAny>>,
    #[pyo3(get)]
    warnings: Vec<String>,
    choices: Option<Vec<Choice>>,
    #[pyo3(get)]
    default: Option<String>,
    #[pyo3(get)]
    body_height: Option<usize>,
}

struct ConfirmBuild {
    title: String,
    body: Vec<Shared>,
    warnings: Vec<String>,
    choices: Option<Vec<CoreChoice>>,
    default: Option<String>,
    body_height: Option<usize>,
}

/// An `Arc`'d renderable as a renderable.
struct ArcRenderable(Shared);

impl Renderable for ArcRenderable {
    fn rich_render(
        &self,
        console: &rich::Console,
        options: &rich::console::ConsoleOptions,
    ) -> Vec<rich::Segment> {
        self.0.rich_render(console, options)
    }

    fn measure(
        &self,
        console: &rich::Console,
        options: &rich::console::ConsoleOptions,
    ) -> rich::measure::Measurement {
        self.0.measure(console, options)
    }
}

impl Build for ConfirmBuild {
    type C = CoreConfirm;

    fn build(self) -> CoreConfirm {
        let mut confirm = CoreConfirm::new(self.title);
        for renderable in self.body {
            confirm = confirm.body(ArcRenderable(renderable));
        }
        for warning in self.warnings {
            confirm = confirm.warning(warning);
        }
        if let Some(choices) = self.choices {
            confirm = confirm.choices(choices);
        }
        if let Some(default) = self.default {
            confirm = confirm.default(&default);
        }
        if let Some(rows) = self.body_height {
            confirm = confirm.body_height(rows);
        }
        confirm
    }
}

#[pymethods]
impl Confirm {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        for part in &self.body {
            visit.call(part)?;
        }
        Ok(())
    }

    #[new]
    #[pyo3(signature = (title=String::from("Are you sure?"), *, body=None, warnings=None, choices=None, default=None, body_height=None))]
    fn new(
        title: String,
        body: Option<&Bound<'_, PyAny>>,
        warnings: Option<&Bound<'_, PyAny>>,
        choices: Option<&Bound<'_, PyAny>>,
        default: Option<String>,
        body_height: Option<usize>,
    ) -> PyResult<Self> {
        let warnings: Vec<String> = match warnings.filter(|w| !w.is_none()) {
            Some(warnings) => iterable(warnings, "warnings")?,
            None => Vec::new(),
        };
        let body = match body.filter(|b| !b.is_none()) {
            None => Vec::new(),
            Some(body) if body.is_instance_of::<PyList>() || body.is_instance_of::<PyTuple>() => {
                body.try_iter()?
                    .map(|item| Ok(item?.unbind()))
                    .collect::<PyResult<Vec<_>>>()?
            }
            Some(body) => vec![body.clone().unbind()],
        };
        let choices = match choices.filter(|c| !c.is_none()) {
            None => None,
            Some(choices) => Some(
                choices
                    .try_iter()?
                    .map(|choice| {
                        let choice = choice?;
                        if let Ok(choice) = choice.cast::<Choice>() {
                            return Ok(choice.get().clone());
                        }
                        let (id, label, key): (String, String, String) = choice.extract()?;
                        Choice::new(id, label, &key)
                    })
                    .collect::<PyResult<Vec<_>>>()?,
            ),
        };
        if let Some(choices) = &choices
            && choices.is_empty()
        {
            return Err(PyValueError::new_err("a Confirm needs at least one choice"));
        }
        if let Some(default) = &default {
            let known = match &choices {
                Some(choices) => choices.iter().any(|choice| &choice.id == default),
                None => default == "yes" || default == "no",
            };
            if !known {
                return Err(PyValueError::new_err(format!(
                    "default {default:?} is not one of the choices' ids"
                )));
            }
        }
        Ok(Confirm {
            title,
            body,
            warnings,
            choices,
            default,
            body_height,
        })
    }

    #[getter]
    fn body(&self, py: Python<'_>) -> Vec<Py<PyAny>> {
        self.body.iter().map(|b| b.clone_ref(py)).collect()
    }

    /// The choices (the yes/no pair when none were given).
    #[getter]
    fn choices(&self) -> Vec<Choice> {
        self.choices.clone().unwrap_or_else(|| {
            vec![
                Choice {
                    id: "yes".into(),
                    label: "Yes".into(),
                    key: 'y',
                },
                Choice {
                    id: "no".into(),
                    label: "No".into(),
                    key: 'n',
                },
            ]
        })
    }

    #[pyo3(signature = (**options))]
    fn ask(slf: &Bound<'_, Self>, options: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        super::interact_ask(slf.py(), slf.as_any(), options)
    }

    #[pyo3(signature = (script=None, *, width=80, height=24))]
    fn headless(
        slf: &Bound<'_, Self>,
        script: Option<&Bound<'_, PyAny>>,
        width: u16,
        height: u16,
    ) -> PyResult<Record> {
        super::interact_headless(slf.py(), slf.as_any(), script, width, height)
    }
}

impl Confirm {
    fn prepare(&self, py: Python<'_>) -> ConfirmBuild {
        ConfirmBuild {
            title: self.title.clone(),
            body: self.body.iter().map(|b| shared(b.bind(py))).collect(),
            warnings: self.warnings.clone(),
            choices: self.choices.as_ref().map(|choices| {
                choices
                    .iter()
                    .map(|c| CoreChoice::new(c.id.clone(), c.label.clone(), c.key))
                    .collect()
            }),
            default: self.default.clone(),
            body_height: self.body_height,
        }
    }
}

// ---------------------------------------------------------------------------
// Form

/// A multi-select field: its label, options, those chosen to begin with and
/// how many may be chosen.
struct Multi {
    label: String,
    options: Vec<String>,
    chosen: Vec<String>,
    limit: Option<usize>,
}

impl Multi {
    fn copy(&self) -> Multi {
        Multi {
            label: self.label.clone(),
            options: self.options.clone(),
            chosen: self.chosen.clone(),
            limit: self.limit,
        }
    }
}

enum Field {
    Input(Py<Input>),
    Choice(String, Vec<String>),
    Toggle(String, bool),
    Multi(Multi),
    File(String, Py<super::pickers::FilePicker>),
}

enum FieldBuild {
    Input(InputBuild),
    Choice(String, Vec<String>),
    Toggle(String, bool),
    Multi(Multi),
    File(String, super::pickers::FileBuild),
}

/// `Form(title, *, theme=None)`: named fields answered together. Add fields
/// with `text`, `masked`, `input`, `choice`, `multi`, `toggle` and `file`
/// (each returns the form, so calls chain). Tab and the arrows move between
/// fields; Enter on the last submits, after every field's validation
/// passes. The answer is a `dict` of field name to `str` (text and
/// choices), `bool` (toggles), `list` of `str` (multi-selects) or
/// `pathlib.Path` (files).
#[pyclass(name = "Form", module = "rs_rich.interact", frozen)]
pub(crate) struct Form {
    #[pyo3(get)]
    title: String,
    fields: std::sync::Mutex<Vec<(String, Field)>>,
}

struct FormBuild {
    title: String,
    fields: Vec<(String, FieldBuild)>,
}

impl Build for FormBuild {
    type C = CoreForm;

    fn build(self) -> CoreForm {
        let mut form = CoreForm::new(self.title);
        for (name, field) in self.fields {
            form = match field {
                FieldBuild::Input(input) => form.input(name, input.input()),
                FieldBuild::Choice(label, options) => form.choice(name, label, options),
                FieldBuild::Toggle(label, on) => form.toggle(name, label, on),
                FieldBuild::Multi(multi) => {
                    let form = form
                        .multi(name, multi.label, multi.options)
                        .chosen(multi.chosen);
                    match multi.limit {
                        Some(limit) => form.limit(limit),
                        None => form,
                    }
                }
                FieldBuild::File(label, picker) => form.file(name, label, picker.build()),
            };
        }
        form
    }
}

impl Form {
    fn push<'py>(slf: &Bound<'py, Self>, name: String, field: Field) -> PyResult<Bound<'py, Self>> {
        let this = slf.get();
        let mut fields = this.fields.lock().unwrap_or_else(|p| p.into_inner());
        if fields.iter().any(|(existing, _)| *existing == name) {
            return Err(PyValueError::new_err(format!(
                "the form already has a field named {name:?}"
            )));
        }
        fields.push((name, field));
        Ok(slf.clone())
    }

    fn prepare(&self, py: Python<'_>) -> FormBuild {
        let fields = self.fields.lock().unwrap_or_else(|p| p.into_inner());
        FormBuild {
            title: self.title.clone(),
            fields: fields
                .iter()
                .map(|(name, field)| {
                    let field = match field {
                        Field::Input(input) => FieldBuild::Input(input.get().prepare(py)),
                        Field::Choice(label, options) => {
                            FieldBuild::Choice(label.clone(), options.clone())
                        }
                        Field::Toggle(label, on) => FieldBuild::Toggle(label.clone(), *on),
                        Field::Multi(multi) => FieldBuild::Multi(multi.copy()),
                        Field::File(label, picker) => {
                            FieldBuild::File(label.clone(), picker.get().prepare())
                        }
                    };
                    (name.clone(), field)
                })
                .collect(),
        }
    }
}

#[pymethods]
impl Form {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        // Never block in the collector: a form being changed is alive.
        if let Ok(fields) = self.fields.try_lock() {
            for (_, field) in fields.iter() {
                match field {
                    Field::Input(input) => visit.call(input)?,
                    Field::File(_, picker) => visit.call(picker)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    #[new]
    fn new(title: String) -> Self {
        Form {
            title,
            fields: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// A text field; the keywords are `Input`'s.
    #[pyo3(signature = (name, label, *, value=String::new(), placeholder=None, default=None, help=None, validate=None))]
    #[allow(clippy::too_many_arguments)]
    fn text<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        label: String,
        value: String,
        placeholder: Option<String>,
        default: Option<String>,
        help: Option<String>,
        validate: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, Self>> {
        let input = Input::build(
            label,
            value,
            placeholder,
            default,
            help,
            false,
            None,
            validate,
            None,
            None,
            5,
        )?;
        Form::push(slf, name, Field::Input(Py::new(slf.py(), input)?))
    }

    /// A masked text field, for passwords and tokens.
    #[pyo3(signature = (name, label, *, default=None, validate=None))]
    fn masked<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        label: String,
        default: Option<String>,
        validate: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, Self>> {
        let input = Input::build(
            label,
            String::new(),
            None,
            default,
            None,
            true,
            None,
            validate,
            None,
            None,
            5,
        )?;
        Form::push(slf, name, Field::Input(Py::new(slf.py(), input)?))
    }

    /// A text field from a configured `Input`; its prompt is the label.
    fn input<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        input: Bound<'py, Input>,
    ) -> PyResult<Bound<'py, Self>> {
        Form::push(slf, name, Field::Input(input.unbind()))
    }

    /// One of `options`, changed with Left, Right or Space.
    fn choice<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        label: String,
        options: Vec<String>,
    ) -> PyResult<Bound<'py, Self>> {
        if options.is_empty() {
            return Err(PyValueError::new_err("a choice needs at least one option"));
        }
        Form::push(slf, name, Field::Choice(label, options))
    }

    /// Any number of `options`: Left and Right move between them, Space (or
    /// `x`) chooses one. `chosen` are chosen to begin with; `limit` is the
    /// most that may be. Answers a `list` of the options chosen, in the
    /// options' order.
    #[pyo3(signature = (name, label, options, *, chosen=Vec::new(), limit=None))]
    fn multi<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        label: String,
        options: Vec<String>,
        chosen: Vec<String>,
        limit: Option<usize>,
    ) -> PyResult<Bound<'py, Self>> {
        if options.is_empty() {
            return Err(PyValueError::new_err(
                "a multi-select needs at least one option",
            ));
        }
        if let Some(unknown) = chosen.iter().find(|c| !options.contains(c)) {
            return Err(PyValueError::new_err(format!(
                "{unknown:?} is not one of the options"
            )));
        }
        let multi = Multi {
            label,
            options,
            chosen,
            limit,
        };
        Form::push(slf, name, Field::Multi(multi))
    }

    /// A path picked with `picker` (a `FilePicker`: its root, mode,
    /// extensions and jail apply). Space opens it under the field; picking
    /// closes it, and Escape closes it with no change. Answers a
    /// `pathlib.Path`: the path picked, else the picker's `default`; with
    /// neither, the field fails.
    fn file<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        label: String,
        picker: Bound<'py, super::pickers::FilePicker>,
    ) -> PyResult<Bound<'py, Self>> {
        if picker.get().is_multiple() {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "a Form's file field picks one path: FilePicker(multiple=True) is not one",
            ));
        }
        Form::push(slf, name, Field::File(label, picker.unbind()))
    }

    /// Yes or no, changed with Space, Left, Right, `y` and `n`.
    #[pyo3(signature = (name, label, on=false))]
    fn toggle<'py>(
        slf: &Bound<'py, Self>,
        name: String,
        label: String,
        on: bool,
    ) -> PyResult<Bound<'py, Self>> {
        Form::push(slf, name, Field::Toggle(label, on))
    }

    /// The field names, in order.
    #[getter]
    fn fields(&self) -> Vec<String> {
        let fields = self.fields.lock().unwrap_or_else(|p| p.into_inner());
        fields.iter().map(|(name, _)| name.clone()).collect()
    }

    #[pyo3(signature = (**options))]
    fn ask(slf: &Bound<'_, Self>, options: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        super::interact_ask(slf.py(), slf.as_any(), options)
    }

    #[pyo3(signature = (script=None, *, width=80, height=24))]
    fn headless(
        slf: &Bound<'_, Self>,
        script: Option<&Bound<'_, PyAny>>,
        width: u16,
        height: u16,
    ) -> PyResult<Record> {
        super::interact_headless(slf.py(), slf.as_any(), script, width, height)
    }
}

fn answers(py: Python<'_>, answers: Answers) -> PyResult<Py<PyAny>> {
    let dict = PyDict::new(py);
    for (name, value) in answers.into_vec() {
        match value {
            Value::Text(text) => dict.set_item(name, text)?,
            Value::Flag(flag) => dict.set_item(name, flag)?,
            Value::List(list) => dict.set_item(name, list)?,
            // A `pathlib.Path`, as `FilePicker` answers.
            Value::Path(path) => dict.set_item(name, path)?,
            // An answer this version does not know: its debug form.
            other => dict.set_item(name, format!("{other:?}"))?,
        }
    }
    Ok(dict.into_any().unbind())
}

// ---------------------------------------------------------------------------
// Pager

/// `Pager(renderable, *, search=None, sticky_header=None)`: page any
/// renderable, rendered at the terminal's width. The arrows, Space and
/// PageUp/PageDown scroll; `/` searches, `n` and `N` move between matches;
/// `q` or Escape closes. `sticky_header` keeps lines on top while the rest
/// scroll: a number of lines, or `"table"` for a table's header when the
/// content starts with one. Without a terminal the content is written out.
/// The answer is `None`.
#[pyclass(name = "Pager", module = "rs_rich.interact", frozen)]
pub(crate) struct Pager {
    renderable: Py<PyAny>,
    #[pyo3(get)]
    search: Option<String>,
    sticky: Sticky,
}

/// What a pager keeps on top while the rest scroll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sticky {
    Lines(usize),
    /// A table's header, found in the content.
    Table,
}

impl Sticky {
    fn parse(value: Option<&Bound<'_, PyAny>>) -> PyResult<Sticky> {
        let Some(value) = value.filter(|value| !value.is_none()) else {
            return Ok(Sticky::Lines(0));
        };
        if let Ok(text) = value.extract::<String>() {
            return match text.as_str() {
                "table" => Ok(Sticky::Table),
                _ => Err(PyValueError::new_err(format!(
                    "sticky_header: {text:?} is not a number of lines or \"table\""
                ))),
            };
        }
        // A negative number is the right type with the wrong value.
        if value.extract::<i64>().is_ok_and(|lines| lines < 0) {
            return Err(PyValueError::new_err(
                "sticky_header: a number of lines is at least 0",
            ));
        }
        value
            .extract::<usize>()
            .map(Sticky::Lines)
            .map_err(|_| PyTypeError::new_err("sticky_header is a number of lines or \"table\""))
    }

    fn to_object(self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(match self {
            Sticky::Lines(0) => py.None(),
            Sticky::Lines(lines) => lines.into_pyobject(py)?.into_any().unbind(),
            Sticky::Table => "table".into_pyobject(py)?.into_any().unbind(),
        })
    }
}

struct PagerBuild {
    renderable: Shared,
    search: Option<String>,
    sticky: Sticky,
}

impl Build for PagerBuild {
    type C = CorePager;

    fn build(self) -> CorePager {
        let pager = CorePager::new(ArcRenderable(self.renderable));
        let pager = match self.sticky {
            Sticky::Lines(0) => pager,
            Sticky::Lines(lines) => pager.sticky_header(lines),
            Sticky::Table => pager.sticky_table_header(true),
        };
        match self.search {
            Some(query) => pager.search(query),
            None => pager,
        }
    }
}

#[pymethods]
impl Pager {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.renderable)?;
        Ok(())
    }

    #[new]
    #[pyo3(signature = (renderable, *, search=None, sticky_header=None))]
    fn new(
        renderable: &Bound<'_, PyAny>,
        search: Option<String>,
        sticky_header: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        Ok(Pager {
            renderable: renderable.clone().unbind(),
            search,
            sticky: Sticky::parse(sticky_header)?,
        })
    }

    /// The lines kept on top: a number, `"table"`, or `None`.
    #[getter]
    fn sticky_header(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.sticky.to_object(py)
    }

    #[getter]
    fn renderable(&self, py: Python<'_>) -> Py<PyAny> {
        self.renderable.clone_ref(py)
    }

    #[pyo3(signature = (**options))]
    fn ask(slf: &Bound<'_, Self>, options: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        super::interact_ask(slf.py(), slf.as_any(), options)
    }

    #[pyo3(signature = (script=None, *, width=80, height=24))]
    fn headless(
        slf: &Bound<'_, Self>,
        script: Option<&Bound<'_, PyAny>>,
        width: u16,
        height: u16,
    ) -> PyResult<Record> {
        super::interact_headless(slf.py(), slf.as_any(), script, width, height)
    }
}

// ---------------------------------------------------------------------------
// Components written in Python

/// An event given to a Python component's `handle`: `kind` is `"key"`,
/// `"paste"`, `"resize"`, `"mouse"`, `"link"` (a click on a hyperlink; the
/// URL is `text`), `"tick"` or `"returned"`.
#[pyclass(name = "Event", module = "rs_rich.interact", frozen)]
pub(crate) struct Event {
    #[pyo3(get)]
    kind: &'static str,
    /// The key's name for a key event (`"enter"`, `"down"`, `"ctrl+c"`,
    /// `"a"`, `"space"`).
    #[pyo3(get)]
    key: Option<String>,
    /// The pasted text.
    #[pyo3(get)]
    text: Option<String>,
    /// The new size, for a resize.
    #[pyo3(get)]
    columns: Option<u16>,
    #[pyo3(get)]
    rows: Option<u16>,
    /// A hand-off's exit code, for `returned`.
    #[pyo3(get)]
    code: Option<i32>,
    /// What the mouse did: `"down"`, `"up"`, `"drag"`, `"moved"`,
    /// `"scroll_up"` or `"scroll_down"`.
    #[pyo3(get)]
    mouse: Option<&'static str>,
    /// Where, in the component's own view (0-based).
    #[pyo3(get)]
    column: Option<u16>,
    #[pyo3(get)]
    row: Option<u16>,
    /// The key itself, for `Keymap.action(event)`.
    pressed: Option<Key>,
}

impl Event {
    /// The key pressed, for a key event.
    pub(super) fn pressed(&self) -> Option<Key> {
        self.pressed
    }
}

#[pymethods]
impl Event {
    fn __repr__(&self) -> String {
        match (&self.key, &self.text) {
            (Some(key), _) => format!("Event(key={key:?})"),
            (_, Some(text)) => format!("Event(paste={text:?})"),
            _ => format!("Event({})", self.kind),
        }
    }
}

fn event(value: &CoreEvent) -> Event {
    let mut event = Event {
        kind: "tick",
        key: None,
        text: None,
        columns: None,
        rows: None,
        code: None,
        mouse: None,
        column: None,
        row: None,
        pressed: None,
    };
    match value {
        CoreEvent::Key(key) => {
            event.kind = "key";
            event.key = Some(key.to_string());
            event.pressed = Some(*key);
        }
        CoreEvent::Mouse(mouse) => {
            use rich_interact::MouseKind;
            event.kind = "mouse";
            event.mouse = Some(match mouse.kind {
                MouseKind::Down(_) => "down",
                MouseKind::Up(_) => "up",
                MouseKind::Drag(_) => "drag",
                MouseKind::Moved => "moved",
                MouseKind::ScrollUp => "scroll_up",
                MouseKind::ScrollDown => "scroll_down",
                _ => "other",
            });
            event.column = Some(mouse.column);
            event.row = Some(mouse.row);
        }
        CoreEvent::Link(url) => {
            event.kind = "link";
            event.text = Some(url.clone());
        }
        CoreEvent::Paste(text) => {
            event.kind = "paste";
            event.text = Some(text.clone());
        }
        CoreEvent::Resize { columns, rows } => {
            event.kind = "resize";
            event.columns = Some(*columns);
            event.rows = Some(*rows);
        }
        CoreEvent::Tick => {}
        // Not handed to Python (see `handle`); named for completeness.
        CoreEvent::KeyUp(key) => {
            event.kind = "key_up";
            event.key = Some(key.to_string());
        }
        CoreEvent::Returned(code) => {
            event.kind = "returned";
            event.code = *code;
        }
        // An event this version does not know: kind "other".
        _ => event.kind = "other",
    }
    event
}

/// `Done(value)`: what a Python component's `handle` returns to finish.
#[pyclass(name = "Done", module = "rs_rich.interact", frozen)]
pub(crate) struct Done {
    value: Py<PyAny>,
}

#[pymethods]
impl Done {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.value)?;
        Ok(())
    }

    #[new]
    #[pyo3(signature = (value=None))]
    fn new(py: Python<'_>, value: Option<Py<PyAny>>) -> Self {
        Done {
            value: value.unwrap_or_else(|| py.None()),
        }
    }

    #[getter]
    fn value(&self, py: Python<'_>) -> Py<PyAny> {
        self.value.clone_ref(py)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Done({})", self.value.bind(py).repr()?))
    }
}

/// `Cancel()`: what a Python component's `handle` returns to cancel.
#[pyclass(name = "Cancel", module = "rs_rich.interact", frozen)]
pub(crate) struct Cancel;

#[pymethods]
impl Cancel {
    #[new]
    fn new() -> Self {
        Cancel
    }

    fn __repr__(&self) -> &'static str {
        "Cancel()"
    }
}

/// `Ignored()`: what a Python component's `handle` returns for an event
/// that is not for it, so it bubbles to the container it is in (Tab moves
/// focus, a container's own binding runs). `Component.handle` returns it
/// by default.
#[pyclass(name = "Ignored", module = "rs_rich.interact", frozen)]
pub(crate) struct Ignored;

#[pymethods]
impl Ignored {
    #[new]
    fn new() -> Self {
        Ignored
    }

    fn __repr__(&self) -> &'static str {
        "Ignored()"
    }
}

/// What a Python callback's result means: `None` carries on, `Done(value)`
/// finishes, `Cancel()` cancels and `Ignored()` leaves the event to the
/// container (the classes themselves count as their instances). `what`
/// names the callback in the error for anything else.
pub(super) fn flow(result: &Bound<'_, PyAny>, what: &str) -> PyResult<Flow<Py<PyAny>>> {
    let py = result.py();
    if result.is_none() {
        Ok(Flow::Continue)
    } else if let Ok(done) = result.cast::<Done>() {
        Ok(Flow::Done(done.get().value.clone_ref(py)))
    } else if result.is_instance_of::<Cancel>() || result.is(py.get_type::<Cancel>().as_any()) {
        Ok(Flow::Cancel)
    } else if result.is_instance_of::<Ignored>() || result.is(py.get_type::<Ignored>().as_any()) {
        Ok(Flow::Ignored)
    } else {
        Err(PyTypeError::new_err(format!(
            "{what} must return None, Done(value), Cancel() or Ignored(), got {}",
            result.repr()?
        )))
    }
}

/// A Python object as a component. Two kinds:
///
/// - a subclass of `Component` (`subclass`): `render(context)`,
///   `handle(event)`, and `keymap()`, `focusable()`, `mouse()`, `tick()`,
///   `start(context)` and `default_value()`, each with a default;
/// - any object with `render(width, height)` and `handle(event)` (the
///   0.0.13 protocol), and an optional `default_value()`.
///
/// `handle` returns a flow (see [`flow`]); `render` a renderable (`str`
/// is console markup) or `None`. An exception in any of them ends the run
/// and is raised from it.
pub(super) struct PyComponent {
    object: Py<PyAny>,
    subclass: bool,
    failed: bool,
}

impl PyComponent {
    pub(super) fn new(object: Py<PyAny>, subclass: bool) -> PyComponent {
        PyComponent {
            object,
            subclass,
            failed: false,
        }
    }

    /// Whether a Python exception is pending: this component's, or one
    /// from anywhere else in the run.
    fn stopped(&self) -> bool {
        self.failed || renderable::has_pending()
    }

    /// Call `method` with the arguments `args` makes, and convert the
    /// result, with the GIL; an exception is kept for the run (`None`).
    fn call<T>(
        &self,
        method: &str,
        args: impl for<'py> FnOnce(Python<'py>) -> PyResult<Bound<'py, PyTuple>>,
        convert: impl for<'py> FnOnce(&Bound<'py, PyAny>) -> PyResult<T>,
    ) -> Option<T> {
        Python::attach(|py| {
            let result = args(py)
                .and_then(|args| self.object.bind(py).call_method1(method, args))
                .and_then(|result| convert(&result));
            result
                .map_err(|error| renderable::report_error(py, error))
                .ok()
        })
    }

    /// The one argument `render` and `start` take: the context.
    fn context<'py>(py: Python<'py>, context: &Context<'_>) -> PyResult<Bound<'py, PyTuple>> {
        let context = Py::new(py, compose::PyContext::new(context))?;
        PyTuple::new(py, [context])
    }

    /// A flow, or, when the call raised, the end of this component.
    fn settle(&mut self, flow: Option<Flow<Py<PyAny>>>) -> Flow<Py<PyAny>> {
        flow.unwrap_or_else(|| {
            self.failed = true;
            Flow::Cancel
        })
    }
}

impl Build for PyComponent {
    type C = PyComponent;

    fn build(self) -> PyComponent {
        self
    }
}

impl Component for PyComponent {
    type Output = Py<PyAny>;

    fn start(&mut self, context: &Context<'_>) -> Flow<Py<PyAny>> {
        if !self.subclass {
            return Flow::Continue;
        }
        if self.stopped() {
            return Flow::Cancel;
        }
        let flow = self.call(
            "start",
            |py| Self::context(py, context),
            |result| match flow(result, "start()")? {
                // Nothing is being handled yet: nothing to leave to anyone.
                Flow::Ignored => Ok(Flow::Continue),
                flow => Ok(flow),
            },
        );
        self.settle(flow)
    }

    fn handle(&mut self, value: &CoreEvent, _: &Context<'_>) -> Flow<Py<PyAny>> {
        // An exception from `render` (kept for the scope) ends it too.
        if self.stopped() {
            return Flow::Cancel;
        }
        // Key releases are not part of the Python component protocol: a
        // `handle` written for presses would take them for presses.
        if matches!(value, CoreEvent::KeyUp(_)) {
            return Flow::Ignored;
        }
        let flow = self.call(
            "handle",
            |py| PyTuple::new(py, [Py::new(py, event(value))?]),
            |result| flow(result, "handle()"),
        );
        self.settle(flow)
    }

    fn render(&self, context: &Context<'_>) -> View {
        if self.stopped() {
            return View::default();
        }
        let keep = |result: &Bound<'_, PyAny>| -> PyResult<Option<Py<PyAny>>> {
            Ok((!result.is_none()).then(|| result.clone().unbind()))
        };
        let rendered = if self.subclass {
            self.call("render", |py| Self::context(py, context), keep)
        } else {
            let size = (context.width, context.height);
            self.call("render", |py| size.into_pyobject(py), keep)
        };
        match rendered.flatten() {
            Some(renderable) => View::new(context.lines(&PyRenderable::new(renderable))),
            None => View::default(),
        }
    }

    fn tick(&self) -> Option<Duration> {
        if !self.subclass || self.stopped() {
            return None;
        }
        self.call(
            "tick",
            |py| Ok(PyTuple::empty(py)),
            |result| {
                let Some(seconds) = result.extract::<Option<f64>>()? else {
                    return Ok(None);
                };
                match Duration::try_from_secs_f64(seconds) {
                    Ok(interval) if !interval.is_zero() => Ok(Some(interval)),
                    _ => Err(PyValueError::new_err(format!(
                        "tick() must return None or a positive number of seconds, got {seconds}"
                    ))),
                }
            },
        )
        .flatten()
    }

    fn mouse(&self) -> bool {
        self.subclass
            && !self.stopped()
            && self
                .call(
                    "mouse",
                    |py| Ok(PyTuple::empty(py)),
                    |result| result.is_truthy(),
                )
                .unwrap_or(false)
    }

    fn keymap(&self) -> Keymap {
        if !self.subclass || self.stopped() {
            return Keymap::default();
        }
        self.call(
            "keymap",
            |py| Ok(PyTuple::empty(py)),
            |result| super::keymap::keymap_of(result, "keymap()"),
        )
        .unwrap_or_default()
    }

    fn focusable(&self) -> bool {
        if self.stopped() {
            return false;
        }
        if !self.subclass {
            return true;
        }
        self.call(
            "focusable",
            |py| Ok(PyTuple::empty(py)),
            |result| result.is_truthy(),
        )
        .unwrap_or(false)
    }

    fn default_value(&self) -> Option<Py<PyAny>> {
        Python::attach(|py| {
            let object = self.object.bind(py);
            let method = object.getattr_opt("default_value").ok()??;
            match method.call0() {
                Ok(value) if value.is_none() => None,
                Ok(value) => Some(value.unbind()),
                Err(error) => {
                    renderable::report_error(py, error);
                    None
                }
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Children of containers

/// The node for a component of this module, a picker, or a Python
/// component, if `component` is one. A built-in's answer finishes its
/// container with the answer's Python value (see `compose::leaf`).
pub(super) fn leaf(py: Python<'_>, component: &Bound<'_, PyAny>) -> PyResult<Option<Node>> {
    if let Ok(select) = component.cast::<Select>() {
        let select = select.get();
        let items: Vec<Py<Item>> = select.items.iter().map(|i| i.clone_ref(py)).collect();
        return Ok(Some(compose::leaf(
            select.prepare(py)?,
            move |py, index| Ok(items[index].get().value.clone_ref(py)),
        )));
    }
    if let Ok(multi) = component.cast::<MultiSelect>() {
        let multi = multi.get();
        let items: Vec<Py<Item>> = multi.items.iter().map(|i| i.clone_ref(py)).collect();
        return Ok(Some(compose::leaf(
            multi.prepare(py)?,
            move |py, indices| {
                let values = indices
                    .into_iter()
                    .map(|index| items[index].get().value.clone_ref(py));
                Ok(PyList::new(py, values)?.into_any().unbind())
            },
        )));
    }
    if let Ok(input) = component.cast::<Input>() {
        return Ok(Some(compose::leaf(input.get().prepare(py), |py, text| {
            Ok(PyString::new(py, &text).into_any().unbind())
        })));
    }
    if let Ok(confirm) = component.cast::<Confirm>() {
        return Ok(Some(compose::leaf(confirm.get().prepare(py), |py, id| {
            Ok(PyString::new(py, &id).into_any().unbind())
        })));
    }
    if let Ok(form) = component.cast::<Form>() {
        return Ok(Some(compose::leaf(form.get().prepare(py), answers)));
    }
    if let Ok(pager) = component.cast::<Pager>() {
        let build = PagerBuild {
            renderable: shared(pager.get().renderable.bind(py)),
            search: pager.get().search.clone(),
            sticky: pager.get().sticky,
        };
        return Ok(Some(compose::leaf(build, |py, ()| Ok(py.None()))));
    }
    if let Some(node) = super::pickers::leaf(component)? {
        return Ok(Some(node));
    }
    if let Some(node) = super::order_date::leaf(component)? {
        return Ok(Some(node));
    }
    if let Some(node) = super::log_view::leaf(component)? {
        return Ok(Some(node));
    }
    if let Some(node) = super::review_jump::leaf(component)? {
        return Ok(Some(node));
    }
    if component.is_instance_of::<compose::Base>() {
        let object = PyComponent::new(component.clone().unbind(), true);
        return Ok(Some(Box::new(move || Box::new(object))));
    }
    if component.hasattr("handle")? && component.hasattr("render")? {
        let object = PyComponent::new(component.clone().unbind(), false);
        return Ok(Some(Box::new(move || Box::new(object))));
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Dispatch

/// Run `component` (one of this module's classes, a container, or a Python
/// component) in `mode`.
pub(crate) fn drive(py: Python<'_>, component: &Bound<'_, PyAny>, mode: Mode) -> PyResult<Record> {
    if let Some(node) = compose::tree(py, component)? {
        let ran = execute(py, compose::Tree(node), mode)?;
        return record(py, ran, Ok);
    }
    if let Ok(select) = component.cast::<Select>() {
        let select = select.get();
        let ran = execute(py, select.prepare(py)?, mode)?;
        return record(py, ran, |index| {
            Ok(select.items[index].get().value.clone_ref(py))
        });
    }
    if let Ok(multi) = component.cast::<MultiSelect>() {
        let multi = multi.get();
        let ran = execute(py, multi.prepare(py)?, mode)?;
        return record(py, ran, |indices| {
            let values = indices
                .into_iter()
                .map(|index| multi.items[index].get().value.clone_ref(py));
            Ok(PyList::new(py, values)?.into_any().unbind())
        });
    }
    if let Ok(input) = component.cast::<Input>() {
        let ran = execute(py, input.get().prepare(py), mode)?;
        return record(py, ran, |text| {
            Ok(PyString::new(py, &text).into_any().unbind())
        });
    }
    if let Ok(confirm) = component.cast::<Confirm>() {
        let ran = execute(py, confirm.get().prepare(py), mode)?;
        return record(py, ran, |id| Ok(PyString::new(py, &id).into_any().unbind()));
    }
    if let Ok(form) = component.cast::<Form>() {
        let ran = execute(py, form.get().prepare(py), mode)?;
        return record(py, ran, |value| answers(py, value));
    }
    if let Ok(pager) = component.cast::<Pager>() {
        let pager = pager.get();
        let build = PagerBuild {
            renderable: shared(pager.renderable.bind(py)),
            search: pager.search.clone(),
            sticky: pager.sticky,
        };
        let ran = execute(py, build, mode)?;
        return record(py, ran, |()| Ok(py.None()));
    }
    let mode = match super::pickers::drive(py, component, mode)? {
        Ok(record) => return Ok(record),
        Err(mode) => mode,
    };
    let mode = match super::order_date::drive(py, component, mode)? {
        Ok(record) => return Ok(record),
        Err(mode) => mode,
    };
    let mode = match super::log_view::drive(py, component, mode)? {
        Ok(record) => return Ok(record),
        Err(mode) => mode,
    };
    let mode = match super::review_jump::drive(py, component, mode)? {
        Ok(record) => return Ok(record),
        Err(mode) => mode,
    };
    if component.hasattr("handle")? && component.hasattr("render")? {
        let build = PyComponent::new(component.clone().unbind(), false);
        let ran = execute(py, build, mode)?;
        return record(py, ran, Ok);
    }
    Err(PyTypeError::new_err(format!(
        "expected an interactive component (Select, MultiSelect, Input, Confirm, Form, Pager, \
         TextArea, FilePicker, ColorPicker, AssetPicker, a Component subclass, a container, or \
         an object with handle() and render()), got {}",
        component.get_type().name()?
    )))
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    // Names other areas already use in the flat native module carry an
    // `Interact` prefix there.
    for (name, class) in [
        ("InteractItem", py.get_type::<Item>()),
        ("InteractAction", py.get_type::<Action>()),
        ("InteractSelect", py.get_type::<Select>()),
        ("InteractMultiSelect", py.get_type::<MultiSelect>()),
        ("InteractInput", py.get_type::<Input>()),
        ("InteractChoice", py.get_type::<Choice>()),
        ("InteractConfirm", py.get_type::<Confirm>()),
        ("InteractForm", py.get_type::<Form>()),
        ("InteractPager", py.get_type::<Pager>()),
        ("InteractEvent", py.get_type::<Event>()),
        ("InteractDone", py.get_type::<Done>()),
        ("InteractCancel", py.get_type::<Cancel>()),
        ("InteractIgnored", py.get_type::<Ignored>()),
    ] {
        m.add(name, class)?;
    }
    Ok(())
}
