//! Accessibility: what each node is (its [`Role`]) and is called, the
//! tree a screen reader bridge or a browser reads
//! ([`Driver::accessibility`](crate::Driver::accessibility)), announcements
//! ([`Announcer`]), and the text mode an
//! [accessible](crate::App::accessible) app draws in.
//!
//! In accessible mode the terminal's real cursor sits on what has the focus
//! (the selected row, the cell, the input's caret), so NVDA, VoiceOver and
//! Orca read it with no bridge; boxes are drawn as blanks, colour is off,
//! and a selected item is marked with `>`. In [linear](crate::App::linear)
//! mode no screen is drawn at all: the tree is written as lines of text
//! ([`AccessNode::describe`]), and then only the lines that changed.

use std::cell::Cell;

use crate::reactive::NodeId;
use crate::screen::{Rect, Screen};

/// What a node is, for assistive technology: ARIA's roles, by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Role {
    /// Layout only: a column, a row, a grid, padding. Left out of the
    /// accessibility tree unless it has a [label](crate::Node::label).
    #[default]
    Group,
    /// A titled part of the screen: a panel.
    Region,
    /// Text: a label, a paragraph.
    Text,
    /// Something to press.
    Button,
    /// A list of items.
    List,
    /// An item of a list.
    ListItem,
    /// A table.
    Table,
    /// A row of a table.
    Row,
    /// A cell of a table.
    Cell,
    /// A tree.
    Tree,
    /// An item of a tree.
    TreeItem,
    /// A tab.
    Tab,
    /// A row of tabs.
    TabList,
    /// A dialog: a modal, a confirmation.
    Dialog,
    /// A menu.
    Menu,
    /// A bar of menus.
    MenuBar,
    /// An item of a menu.
    MenuItem,
    /// Text to edit: an input, a text area.
    TextBox,
    /// A region whose changes are announced: [`live`](crate::Node::live).
    Status,
    /// A log whose new lines are announced.
    Log,
    /// A month of days.
    Grid,
    /// Two panes and the divider between them.
    Separator,
    /// Something [checked](crate::Node::checked_when) or not.
    CheckBox,
    /// A toggle that is on (checked) or off.
    Switch,
    /// A value along a range: a [`slider`](crate::slider). Its value is
    /// the number it holds.
    Slider,
    /// One of a group of options: a [`radio`](crate::radio) group. Its
    /// value is the option chosen.
    RadioGroup,
    /// A field that shows one choice and opens a list of the others: a
    /// [`select_field`](crate::select_field). Its value is the choice.
    ComboBox,
    /// A value in a known range that the user does not change: a
    /// [`dial`](crate::dial). Its value is the reading, as it is said
    /// (`287 Mbps`).
    Meter,
    /// A picture whose name says what it shows: a
    /// [`rating`](crate::rating)'s stars, `4.5 out of 5`.
    Img,
}

impl Role {
    /// The ARIA name: `"button"`, `"listitem"`, `"tablist"`.
    pub fn name(self) -> &'static str {
        match self {
            Role::Group => "group",
            Role::Region => "region",
            Role::Text => "text",
            Role::Button => "button",
            Role::List => "list",
            Role::ListItem => "listitem",
            Role::Table => "table",
            Role::Row => "row",
            Role::Cell => "cell",
            Role::Tree => "tree",
            Role::TreeItem => "treeitem",
            Role::Tab => "tab",
            Role::TabList => "tablist",
            Role::Dialog => "dialog",
            Role::Menu => "menu",
            Role::MenuBar => "menubar",
            Role::MenuItem => "menuitem",
            Role::TextBox => "textbox",
            Role::Status => "status",
            Role::Log => "log",
            Role::Grid => "grid",
            Role::Separator => "separator",
            Role::CheckBox => "checkbox",
            Role::Switch => "switch",
            Role::Slider => "slider",
            Role::RadioGroup => "radiogroup",
            Role::ComboBox => "combobox",
            Role::Meter => "meter",
            Role::Img => "img",
        }
    }

    /// What a screen reader says: `"button"`, `"list item"`, `"text box"`.
    pub fn spoken(self) -> &'static str {
        match self {
            Role::ListItem => "list item",
            Role::TreeItem => "tree item",
            Role::TabList => "tab list",
            Role::MenuBar => "menu bar",
            Role::MenuItem => "menu item",
            Role::TextBox => "text box",
            Role::CheckBox => "check box",
            Role::RadioGroup => "radio group",
            Role::ComboBox => "combo box",
            Role::Img => "image",
            role => role.name(),
        }
    }

    /// Whether the widget holds items and has one selected: its value is
    /// the selected item.
    pub fn has_items(self) -> bool {
        matches!(
            self,
            Role::List
                | Role::Table
                | Role::Tree
                | Role::TabList
                | Role::Menu
                | Role::MenuBar
                | Role::Grid
                | Role::RadioGroup
                | Role::ComboBox
        )
    }
}

/// ARIA's states of a node, besides focus and
/// [disabled](crate::Node::disabled_when). For a widget of items (a list,
/// a table, a tree, tabs, a menu) they are its selected item's: a DOM
/// renderer puts them on that item's element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccessState {
    /// Open (`Some(true)`) or closed: a tree item with children, a
    /// collapsible. `None` when it cannot open.
    pub expanded: Option<bool>,
    /// On or off: a check box, a toggle. `None` when it is neither, or
    /// [mixed](Self::mixed).
    pub checked: Option<bool>,
    /// Neither on nor off: a [three-state check box](crate::checkbox_tri)
    /// whose children are partly checked (ARIA's `aria-checked="mixed"`).
    pub mixed: bool,
    /// Chosen: a list's or a table's selected row, the active tab.
    pub selected: bool,
    /// Working: loading, a task running.
    pub busy: bool,
    /// In [error](crate::Node::error_when): a value that is wrong (ARIA's
    /// `aria-invalid`). It is the node's own, never an item's.
    pub invalid: bool,
    /// The selected item's place among its widget's items: (from 1, of how
    /// many). ARIA's `aria-posinset` and `aria-setsize`.
    pub position: Option<(usize, usize)>,
}

impl AccessState {
    /// A widget of `count` items with item `index` (from 0) selected:
    /// selected, and its place, when there are any.
    pub fn item(index: usize, count: usize) -> AccessState {
        AccessState {
            selected: count > 0,
            position: (count > 0).then(|| (index.min(count - 1) + 1, count)),
            ..AccessState::default()
        }
    }

    /// This state open (`Some(true)`), closed, or neither.
    #[must_use]
    pub fn expanded(mut self, expanded: Option<bool>) -> AccessState {
        self.expanded = expanded;
        self
    }

    /// This state on (`Some(true)`), off, or neither.
    #[must_use]
    pub fn checked(mut self, checked: Option<bool>) -> AccessState {
        self.checked = checked;
        self
    }

    /// This state neither on nor off.
    #[must_use]
    pub fn mixed(mut self, mixed: bool) -> AccessState {
        self.mixed = mixed;
        self
    }

    /// This state selected.
    #[must_use]
    pub fn selected(mut self, selected: bool) -> AccessState {
        self.selected = selected;
        self
    }

    /// This state working.
    #[must_use]
    pub fn busy(mut self, busy: bool) -> AccessState {
        self.busy = busy;
        self
    }

    /// This state in error.
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> AccessState {
        self.invalid = invalid;
        self
    }

    /// This state at this place among its widget's items (from 1, of how many).
    #[must_use]
    pub fn position(mut self, position: Option<(usize, usize)>) -> AccessState {
        self.position = position;
        self
    }
}

/// One node of the accessibility tree.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccessNode {
    /// How many shown ancestors it has in the tree.
    pub depth: usize,
    /// The node's id in the app's tree.
    pub id: NodeId,
    /// What kind of thing it is.
    pub role: Role,
    /// Its [label](crate::Node::label), else the text it shows (for text,
    /// buttons and text boxes) or its title (a panel).
    pub name: String,
    /// What is selected in it (a list's row, a table's row), or what a text
    /// box holds.
    pub value: Option<String>,
    /// It has the focus.
    pub focused: bool,
    /// It takes no input now.
    pub disabled: bool,
    /// Expanded, checked, selected, busy, and the selected item's place.
    pub state: AccessState,
    /// Where it is on the screen.
    pub rect: Rect,
    /// Why it is invalid, when it says
    /// ([`error_message`](crate::Node::error_message), an input's
    /// [`validate`](crate::Node::validate)).
    pub error: Option<String>,
}

impl AccessNode {
    /// A node of `role` named `name`, at the root, with no value, state or
    /// place: what a renderer's tests start from (an app's tree comes from
    /// [`Driver::accessibility`](crate::Driver::accessibility)).
    ///
    /// ```
    /// use intuituive::a11y::{AccessNode, AccessState, Role};
    ///
    /// let mut list = AccessNode::new(7, Role::List, "Files");
    /// list.value = Some("b.txt".into());
    /// list.state = AccessState::item(1, 3);
    /// assert_eq!(list.describe(), "Files, list, 2 of 3: b.txt, selected");
    /// ```
    pub fn new(id: NodeId, role: Role, name: impl Into<String>) -> AccessNode {
        AccessNode {
            depth: 0,
            id,
            role,
            name: name.into(),
            value: None,
            focused: false,
            disabled: false,
            state: AccessState::default(),
            rect: Rect::default(),
            error: None,
        }
    }

    /// The node as one line of plain text, as [linear](crate::App::linear)
    /// mode writes it: its name, its role (unless it is text), the selected
    /// item's place, its value after a colon, then its states.
    ///
    /// ```text
    /// Files, list, 3 of 10: main.rs, selected
    /// Save, button
    /// Search, text box: foo
    /// Wrap lines, check box, checked
    /// All files, check box, mixed
    /// ```
    ///
    /// Empty for a node with nothing to say (blank text).
    pub fn describe(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if !self.name.is_empty() {
            parts.push(&self.name);
        }
        // Text and a status are read as they are.
        let plain = matches!(self.role, Role::Text | Role::Status);
        if !plain {
            parts.push(self.role.spoken());
        }
        let mut line = parts.join(", ");
        if let Some((at, of)) = self.state.position {
            line.push_str(&format!(", {at} of {of}"));
        }
        // A text box named by what it shows says it once.
        if let Some(value) = self.value.as_deref().filter(|v| *v != self.name) {
            line.push_str(": ");
            line.push_str(value);
        }
        if line.is_empty() {
            return line;
        }
        let state = self.state;
        let words = [
            (state.checked == Some(true), "checked"),
            (state.checked == Some(false), "not checked"),
            (state.mixed, "mixed"),
            (state.selected, "selected"),
            (state.expanded == Some(true), "expanded"),
            (state.expanded == Some(false), "collapsed"),
            (state.busy, "busy"),
            (self.disabled, "disabled"),
            (state.invalid, "invalid"),
        ];
        for (_, word) in words.iter().filter(|(on, _)| *on) {
            line.push_str(", ");
            line.push_str(word);
        }
        if let Some(error) = self.error.as_deref().filter(|_| state.invalid) {
            line.push_str(": ");
            line.push_str(error);
        }
        line
    }

    /// Its ARIA attributes, for a DOM renderer: `role`, `aria-label`, and
    /// each state that is set (`aria-expanded`, `aria-checked`,
    /// `aria-selected`, `aria-busy`, `aria-disabled`, `aria-invalid`,
    /// a slider's or a meter's `aria-valuenow`, or `aria-valuetext` for a
    /// value in words, `aria-posinset` and `aria-setsize`). A widget of items' states go
    /// on its selected item's element.
    pub fn aria_attributes(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![("role", self.role.name().to_string())];
        if !self.name.is_empty() {
            out.push(("aria-label", self.name.clone()));
        }
        let state = self.state;
        if let Some(open) = state.expanded {
            out.push(("aria-expanded", open.to_string()));
        }
        if state.mixed {
            out.push(("aria-checked", "mixed".to_string()));
        } else if let Some(on) = state.checked {
            out.push(("aria-checked", on.to_string()));
        }
        for (on, name) in [
            (state.selected, "aria-selected"),
            (state.busy, "aria-busy"),
            (self.disabled, "aria-disabled"),
            (state.invalid, "aria-invalid"),
        ] {
            if on {
                out.push((name, "true".to_string()));
            }
        }
        // A slider's value is its number; a value said in words (a
        // meter's reading with its unit, `3 out of 5`) is its text.
        if let Some(value) = self
            .value
            .as_ref()
            .filter(|_| matches!(self.role, Role::Slider | Role::Meter))
        {
            match value.trim().parse::<f64>() {
                Ok(_) => out.push(("aria-valuenow", value.clone())),
                Err(_) => out.push(("aria-valuetext", value.clone())),
            }
        }
        if let Some((at, of)) = state.position {
            out.push(("aria-posinset", at.to_string()));
            out.push(("aria-setsize", of.to_string()));
        }
        if let Some(error) = self.error.as_ref().filter(|_| state.invalid) {
            out.push(("aria-description", error.clone()));
        }
        out
    }
}

/// Something to say: a toast, a dialog opening, a status that changed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Announcement {
    /// What to say.
    pub text: String,
    /// Say it now, interrupting (a dialog, an error), rather than when the
    /// reader is idle.
    pub urgent: bool,
}

/// Where announcements go as they happen, besides
/// [`Driver::take_announcements`](crate::Driver::take_announcements): a
/// speech command, a log, a browser's live region.
///
/// Open: implement it for types of your own. A method added in a
/// minor comes with a default body.
pub trait Announcer {
    /// Say `announcement`.
    fn announce(&mut self, announcement: &Announcement);
}

impl<F: FnMut(&Announcement)> Announcer for F {
    fn announce(&mut self, announcement: &Announcement) {
        self(announcement)
    }
}

thread_local! {
    /// Whether the app drawing on this thread is in text mode.
    static TEXT_MODE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the frame being drawn is in text mode: no box drawing, a marker
/// on the selected item. Widgets of your own can ask too.
pub fn text_mode() -> bool {
    TEXT_MODE.with(Cell::get)
}

pub(crate) fn set_text_mode(on: bool) {
    TEXT_MODE.with(|mode| mode.set(on));
}

/// What `rect` of `screen` shows, row by row, trimmed, rows joined with a
/// space; without the cells inside `hidden`, where nodes
/// [hidden](crate::Node::access_hidden) from assistive technology are.
pub(crate) fn screen_text(screen: &Screen, rect: Rect, hidden: &[Rect]) -> String {
    // Cell by cell, so wide and many-codepoint graphemes keep to their
    // cells: a wide one belongs to the rectangle its first cell is in.
    let rect = rect.intersection(screen.area());
    let mut out: Vec<String> = Vec::new();
    for row in rect.y..rect.bottom() {
        let text: String = (rect.x..rect.right())
            .filter(|&x| !hidden.iter().any(|h| h.contains(x, row)))
            .map(|x| screen.cell(x, row))
            .filter(|cell| !cell.is_continuation())
            .map(|cell| cell.text())
            .collect();
        let text = text.trim();
        if !text.is_empty() {
            out.push(text.to_string());
        }
    }
    out.join(" ")
}

/// Whether animations may move, by the environment: `RICH_ANIMATION`
/// when set (`0`/`false` or `1`/`true`), else not when rs-rich's
/// `RICH_A11Y` asks for `reduced-motion`, `no-animation` or
/// `screen-reader`, or `NO_COLOR` is set. Animations that honour it
/// (`banner::BannerPlay`, with `art`) hold their still final frame
/// instead; text mode ([`text_mode`]) holds them still too.
/// [`set_motion`] overrides it for the process.
pub fn motion_allowed() -> bool {
    match MOTION.load(std::sync::atomic::Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => motion_allowed_in(&rich_ext::capabilities::SystemEnvironment),
    }
}

/// What [`set_motion`] set: 0 none, 1 on, 2 off.
static MOTION: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Override [`motion_allowed`] for the whole process (`None`: ask the
/// environment again): for tests and recordings that must move, or must
/// hold still, whatever the machine's variables say.
pub fn set_motion(on: Option<bool>) {
    let value = match on {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    MOTION.store(value, std::sync::atomic::Ordering::Relaxed);
}

/// [`motion_allowed`] for the variables of `env`.
pub fn motion_allowed_in(env: &dyn rich_ext::capabilities::Environment) -> bool {
    if let Some(on) = env
        .var("RICH_ANIMATION")
        .and_then(|value| rich_ext::capabilities::parse_bool(&value))
    {
        return on;
    }
    let policy = rich_ext::a11y::AccessibilityPolicy::from_env(env);
    !(policy.no_animation || policy.reduced_motion || policy.screen_reader || policy.monochrome)
}

/// What the environment asks for: (accessible, linear). See [`modes`].
pub(crate) fn from_env() -> (bool, bool) {
    let get = |name: &str| std::env::var(name).ok();
    modes(
        get("INTUITUIVE_ACCESSIBLE").as_deref(),
        get("RICH_A11Y").as_deref(),
    )
}

/// (accessible, linear) for the values of `INTUITUIVE_ACCESSIBLE` and
/// rs-rich's `RICH_A11Y`: `linear` asks for linear mode, anything else but
/// `0` or `false` for the cursor-tracking mode; with it unset or empty,
/// `RICH_A11Y` naming `screen-reader` asks for the cursor-tracking mode.
pub(crate) fn modes(intuituive: Option<&str>, rich: Option<&str>) -> (bool, bool) {
    fn set(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|v| !v.is_empty())
    }
    if let Some(value) = set(intuituive) {
        if value.eq_ignore_ascii_case("linear") {
            return (true, true);
        }
        return (value != "0" && !value.eq_ignore_ascii_case("false"), false);
    }
    let reader = set(rich).is_some_and(|list| {
        list.split(',')
            .any(|item| item.trim().eq_ignore_ascii_case("screen-reader"))
    });
    (reader, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_says_whether_animations_move() {
        use rich_ext::capabilities::MapEnvironment;
        let env = MapEnvironment::tty;
        assert!(motion_allowed_in(&env()));
        assert!(!motion_allowed_in(
            &env().var("RICH_A11Y", "reduced-motion")
        ));
        assert!(!motion_allowed_in(&env().var("RICH_A11Y", "no-animation")));
        assert!(!motion_allowed_in(&env().var("NO_COLOR", "1")));
        assert!(!motion_allowed_in(&env().var("RICH_ANIMATION", "0")));
        assert!(motion_allowed_in(
            &env()
                .var("RICH_A11Y", "reduced-motion")
                .var("RICH_ANIMATION", "1")
        ));
    }

    #[test]
    fn the_environment_picks_the_mode() {
        let cases = [
            (None, None, (false, false)),
            (Some(""), None, (false, false)),
            (Some("1"), None, (true, false)),
            (Some("yes"), None, (true, false)),
            (Some("0"), None, (false, false)),
            (Some("FALSE"), None, (false, false)),
            (Some("linear"), None, (true, true)),
            (Some(" Linear "), None, (true, true)),
            // INTUITUIVE_ACCESSIBLE wins over RICH_A11Y.
            (Some("0"), Some("screen-reader"), (false, false)),
            (Some("linear"), Some("screen-reader"), (true, true)),
            (None, Some("motion, screen-reader"), (true, false)),
            (Some(""), Some("screen-reader"), (true, false)),
            (None, Some("motion"), (false, false)),
        ];
        for (intuituive, rich, mode) in cases {
            assert_eq!(modes(intuituive, rich), mode, "{intuituive:?} {rich:?}");
        }
    }

    fn node(role: Role, name: &str, value: Option<&str>, state: AccessState) -> AccessNode {
        AccessNode {
            depth: 0,
            id: NodeId::default(),
            role,
            name: name.into(),
            value: value.map(str::to_string),
            focused: false,
            disabled: false,
            state,
            error: None,
            rect: Rect::default(),
        }
    }

    #[test]
    fn nodes_describe_themselves_on_one_line() {
        let none = AccessState::default();
        let item = AccessState {
            selected: true,
            position: Some((3, 10)),
            ..none
        };
        let cases = [
            (
                node(Role::List, "Files", Some("main.rs"), item),
                "Files, list, 3 of 10: main.rs, selected",
            ),
            (node(Role::Button, "Save", None, none), "Save, button"),
            (
                node(Role::TextBox, "Search", Some("foo"), none),
                "Search, text box: foo",
            ),
            (
                node(Role::TextBox, "Name: Ada", Some("Name: Ada"), none),
                "Name: Ada, text box",
            ),
            (node(Role::Text, "Ready", None, none), "Ready"),
            (node(Role::Status, "3 done", None, none), "3 done"),
            (node(Role::Text, "", None, none), ""),
            (
                node(Role::TabList, "", Some("Logs"), item),
                "tab list, 3 of 10: Logs, selected",
            ),
            (
                node(
                    Role::CheckBox,
                    "Wrap",
                    None,
                    AccessState {
                        checked: Some(false),
                        ..none
                    },
                ),
                "Wrap, check box, not checked",
            ),
            (
                node(
                    Role::Tree,
                    "",
                    Some("src"),
                    AccessState {
                        expanded: Some(false),
                        busy: true,
                        ..item
                    },
                ),
                "tree, 3 of 10: src, selected, collapsed, busy",
            ),
        ];
        for (node, line) in cases {
            assert_eq!(node.describe(), line);
        }
        let mut off = node(Role::Button, "Send", None, none);
        off.disabled = true;
        assert_eq!(off.describe(), "Send, button, disabled");
        off.state.invalid = true;
        assert_eq!(off.describe(), "Send, button, disabled, invalid");
    }

    #[test]
    fn states_map_to_aria_attributes() {
        let mut tree = node(
            Role::Tree,
            "Files",
            Some("src"),
            AccessState {
                expanded: Some(true),
                checked: None,
                mixed: false,
                selected: true,
                busy: true,
                invalid: true,
                position: Some((1, 4)),
            },
        );
        tree.disabled = true;
        let expected = [
            ("role", "tree"),
            ("aria-label", "Files"),
            ("aria-expanded", "true"),
            ("aria-selected", "true"),
            ("aria-busy", "true"),
            ("aria-disabled", "true"),
            ("aria-invalid", "true"),
            ("aria-posinset", "1"),
            ("aria-setsize", "4"),
        ];
        let expected: Vec<(&str, String)> =
            expected.iter().map(|(k, v)| (*k, v.to_string())).collect();
        assert_eq!(tree.aria_attributes(), expected);
        let check = AccessState {
            checked: Some(false),
            ..AccessState::default()
        };
        assert_eq!(
            node(Role::CheckBox, "", None, check).aria_attributes(),
            [
                ("role", "checkbox".to_string()),
                ("aria-checked", "false".to_string())
            ]
        );
    }
}
