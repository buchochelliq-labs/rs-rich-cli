//! Ready-made components (0.0.13 workstream 3), built from the crate's
//! primitives: [`Item`](crate::Item), [`Viewport`](crate::Viewport) and the
//! [fuzzy](crate::fuzzy) matcher. Each works under both drivers, degrades to
//! a line-based prompt without a terminal, and is styled by one [`ComponentTheme`].

mod approve;
mod asset;
mod color;
mod confirm;
mod date;
#[cfg(feature = "data")]
mod explore;
mod file;
mod form;
mod input;
mod jump;
mod log;
mod pager;
mod paginator;
mod reorder;
mod select;
mod textarea;
mod theme;
mod views;

pub use approve::{ApprovalQueue, ApprovalReport, Decision, Verdict, approve_keymap};
pub use asset::{AssetKind, AssetPicker, BOX_STYLES, emoji};
pub use color::{ColorFormat, ColorPicker};
pub use confirm::{Choice, Confirm};
pub use date::{DatePicker, DateTimePicker, TimePicker, date_keymap};
#[cfg(feature = "data")]
pub use explore::{DataExplorer, explore_keymap, json_path};
pub use file::{FileMode, FilePicker, MultiFilePicker, display_name, display_path};
pub use form::{Answers, Form, FormValue};
pub use input::{Input, Provider, Suggestion, input_keymap};
pub use jump::{Jump, JumpGroup, JumpHit, JumpIndex, JumpSource, Jumped, jump_keymap};
pub use log::{LogEvent, LogView, log_filter_keymap, log_view_keymap};
pub use pager::{Pager, pager_keymap, pager_search_keymap, table_header_rows};
pub use paginator::{Paginator, PaginatorStyle, paginator_keymap};
pub use reorder::{Reorder, move_item, reorder_keymap};
pub use select::{MultiSelect, PreviewLayout, Select, select_keymap};
pub use textarea::TextArea;
pub use theme::{THEME_SAMPLE, ThemePicker};
pub use views::{TableSelect, TreeSelect, table_keymap, tree_keymap};

use rich::Style;

/// The styles and symbols every component draws with:
/// `ComponentTheme::default()` and the setters.
///
/// ```
/// use rich_interact::ComponentTheme;
///
/// let theme = ComponentTheme::default().pointer(">").checked("[x]");
/// assert_eq!(theme.pointer, ">");
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ComponentTheme {
    /// The mark before a question (`?`).
    pub question: String,
    /// The question mark's style.
    pub question_style: Style,
    /// The question's text.
    pub prompt: Style,
    /// The focused row's pointer (`❯`).
    pub pointer: String,
    /// The pointer's style.
    pub pointer_style: Style,
    /// The focused row.
    pub focused: Style,
    /// Characters a filter matched.
    pub matched: Style,
    /// A checked box (`◉`).
    pub checked: String,
    /// An unchecked box (`○`).
    pub unchecked: String,
    /// A checked box's style.
    pub checked_style: Style,
    /// Hints, counts and descriptions.
    pub hint: Style,
    /// Errors (a validator's message).
    pub error: Style,
    /// A finished component's answer.
    pub answer: Style,
    /// Borders and rules.
    pub border: Style,
}

impl ComponentTheme {
    /// This theme with another `question`.
    #[must_use]
    pub fn question(mut self, question: impl Into<String>) -> ComponentTheme {
        self.question = question.into();
        self
    }

    /// This theme with another `question_style`.
    #[must_use]
    pub fn question_style(mut self, question_style: Style) -> ComponentTheme {
        self.question_style = question_style;
        self
    }

    /// This theme with another `prompt`.
    #[must_use]
    pub fn prompt(mut self, prompt: Style) -> ComponentTheme {
        self.prompt = prompt;
        self
    }

    /// This theme with another `pointer`.
    #[must_use]
    pub fn pointer(mut self, pointer: impl Into<String>) -> ComponentTheme {
        self.pointer = pointer.into();
        self
    }

    /// This theme with another `pointer_style`.
    #[must_use]
    pub fn pointer_style(mut self, pointer_style: Style) -> ComponentTheme {
        self.pointer_style = pointer_style;
        self
    }

    /// This theme with another `focused`.
    #[must_use]
    pub fn focused(mut self, focused: Style) -> ComponentTheme {
        self.focused = focused;
        self
    }

    /// This theme with another `matched`.
    #[must_use]
    pub fn matched(mut self, matched: Style) -> ComponentTheme {
        self.matched = matched;
        self
    }

    /// This theme with another `checked`.
    #[must_use]
    pub fn checked(mut self, checked: impl Into<String>) -> ComponentTheme {
        self.checked = checked.into();
        self
    }

    /// This theme with another `unchecked`.
    #[must_use]
    pub fn unchecked(mut self, unchecked: impl Into<String>) -> ComponentTheme {
        self.unchecked = unchecked.into();
        self
    }

    /// This theme with another `checked_style`.
    #[must_use]
    pub fn checked_style(mut self, checked_style: Style) -> ComponentTheme {
        self.checked_style = checked_style;
        self
    }

    /// This theme with another `hint`.
    #[must_use]
    pub fn hint(mut self, hint: Style) -> ComponentTheme {
        self.hint = hint;
        self
    }

    /// This theme with another `error`.
    #[must_use]
    pub fn error(mut self, error: Style) -> ComponentTheme {
        self.error = error;
        self
    }

    /// This theme with another `answer`.
    #[must_use]
    pub fn answer(mut self, answer: Style) -> ComponentTheme {
        self.answer = answer;
        self
    }

    /// This theme with another `border`.
    #[must_use]
    pub fn border(mut self, border: Style) -> ComponentTheme {
        self.border = border;
        self
    }
}

fn style(definition: &str) -> Style {
    Style::parse(definition).expect("a built-in style")
}

impl Default for ComponentTheme {
    fn default() -> Self {
        ComponentTheme {
            question: "?".into(),
            question_style: style("bold green"),
            prompt: style("bold"),
            pointer: "❯".into(),
            pointer_style: style("bold magenta"),
            focused: style("bold"),
            matched: style("bold magenta"),
            checked: "◉".into(),
            unchecked: "○".into(),
            checked_style: style("green"),
            hint: style("dim"),
            error: style("red"),
            answer: style("cyan"),
            border: style("dim"),
        }
    }
}

// The line helpers moved to the public kit (0.0.14); the components use
// them from there.
pub(crate) use crate::kit::{fit, highlight, pad, pasted, plain, question, shown, text, width};
