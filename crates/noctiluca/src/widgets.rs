//! Web widgets: a page's controls as stock intuiTUIve widgets.
//!
//! Each adapter wraps one stock widget (`button`, `input`, `checkbox`,
//! `radio`, `select_field`, `slider`) and binds it to a control of the
//! page model: the widget's signal follows the page, and what the user
//! does to it becomes a guarded action on the tab ([`crate::tab`]). The
//! stock widgets are called only through the small `stock_*` functions
//! at the top, so they can switch to intuiTUIve's coming controls (live
//! labels, the three-state check box, keyed options: C1 to C3 of the
//! design note) in one place each.
//!
//! A text field is a [`DraftField`]: typing edits a draft here; Enter
//! commits it with the value it was based on, and the tab refuses the
//! commit as a conflict if the page changed the value meanwhile. A change
//! the page makes under an edited draft marks the field in conflict, and
//! never overwrites what was typed. Ctrl+R takes the page's value.
//!
//! A select is chosen the same way: a page's select can do anything when
//! its value changes (a sort control reloads the page), so the arrows and
//! letters only show another option, and Enter applies it (Esc puts the
//! page's back). Its menu (Enter or Space with nothing to apply, or a
//! click) applies the option picked in it, as a browser's open list does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rich_intuituive::prelude::*;
use rich_intuituive::{
    CheckState, SelectOption, button_of, checkbox_of, radio_keyed, select_field_keyed, slider,
    switch_of,
};

use crate::app::Browser;
use crate::clean::markup;
use crate::draft::{DraftField, DraftState};
use crate::engine::NodeId;
use crate::model::{Check, Control, Page, Role};
use crate::tab::{Intent, Refusal, describe};

// The stock widgets, one function each: intuiTUIve's controls with live
// labels (C1), the three-state check box (C2) and keyed options (C3).

/// A button whose label follows the page's name for it.
fn stock_button(
    label: impl Fn() -> String + 'static,
    on_press: impl FnMut(&mut Ctx) + 'static,
) -> Node {
    button_of(label, on_press)
}

/// A check box with the page's three states: off, on, mixed.
fn stock_checkbox(label: impl Fn() -> String + 'static, state: Signal<CheckState>) -> Node {
    checkbox_of(label, state)
}

fn stock_switch(label: impl Fn() -> String + 'static, on: Signal<bool>) -> Node {
    switch_of(label, on)
}

/// Radio buttons keyed by their own nodes.
fn stock_radio(
    options: impl Fn() -> Vec<SelectOption<NodeId>> + 'static,
    selected: Signal<Option<NodeId>>,
) -> Node {
    radio_keyed(options, selected)
}

/// A select keyed by its options' own nodes, each with its availability:
/// two options with one value stay apart, and a disabled one cannot be
/// chosen in any way.
fn stock_select(
    options: impl Fn() -> Vec<SelectOption<NodeId>> + 'static,
    selected: Signal<Option<NodeId>>,
) -> Node {
    select_field_keyed(options, selected)
}

fn stock_slider(value: Signal<f64>, range: std::ops::RangeInclusive<f64>, step: f64) -> Node {
    slider(value, range, step)
}

fn stock_input(text: Signal<String>) -> Node {
    input(text)
}

/// The state behind one control's widget, kept across readings of the
/// page while the control is there.
#[derive(Debug)]
pub struct WebControl {
    /// The control's node in the page.
    pub node: NodeId,
    /// A text field's text.
    pub text: Signal<String>,
    /// A check box's state.
    pub check: Signal<CheckState>,
    /// A switch's state.
    pub on: Signal<bool>,
    /// The chosen option of a select, or radio of a group, by its node.
    pub key: Signal<Option<NodeId>>,
    /// A radio group's radios, by node.
    pub group: RefCell<Vec<NodeId>>,
    /// A range's or a number field's value.
    pub number: Signal<f64>,
    /// A text field's edit, committed to the page with a check.
    pub draft: RefCell<DraftField<String>>,
    /// The draft's state, for the line beside the field.
    pub status: Signal<String>,
    /// An action is on its way: the widget does not follow the page until
    /// it is answered.
    pub pending: Cell<bool>,
    /// A select shows an option the arrows or letters reached, not yet
    /// applied: it does not follow the page until Enter or Esc.
    pub choosing: Cell<bool>,
    /// Writes of `key` made here to show an option, not to apply one:
    /// its watcher passes over them.
    pub shown_writes: Cell<u32>,
    /// The widget's node, to focus it.
    pub widget: Cell<Option<rich_intuituive::NodeId>>,
}

impl WebControl {
    /// The state for `control`, from the page's reading of it.
    pub fn new(control: &Control) -> WebControl {
        let value = control.value.clone().unwrap_or_default();
        WebControl {
            node: control.node,
            text: signal(value.clone()),
            check: signal(check_state(control.checked)),
            on: signal(control.checked == Some(Check::On)),
            key: signal(control.options.iter().find(|o| o.selected).map(|o| o.key)),
            group: RefCell::new(Vec::new()),
            number: signal(value.parse().unwrap_or(0.0)),
            draft: RefCell::new(DraftField::new(value, control.state_revision)),
            status: signal(String::new()),
            pending: Cell::new(false),
            choosing: Cell::new(false),
            shown_writes: Cell::new(0),
            widget: Cell::new(None),
        }
    }

    /// Follow the page's reading of the control.
    pub fn sync(&self, page: &Page, control: &Control) {
        if control.role.is_text() {
            let value = control.value.clone().unwrap_or_default();
            let mut draft = self.draft.borrow_mut();
            // What was typed since the draft last heard of the field (its
            // `on_write` runs after the keys, and a reading can come
            // between the two) is the draft's first: without it the draft
            // reads as clean, and the field is put back to the page's
            // value, the keys just typed lost.
            let typed = self.text.get_untracked();
            if *draft.draft() != typed {
                let _ = draft.set(typed);
            }
            draft.observe(value, control.state_revision);
            if *draft.state() == DraftState::Clean && self.text.get_untracked() != *draft.draft() {
                self.text.set(draft.draft().clone());
            }
            let status = status_of(draft.state());
            drop(draft);
            self.status.set(status);
            return;
        }
        if self.pending.get() {
            return;
        }
        let state = check_state(control.checked);
        if self.check.get_untracked() != state {
            self.check.set(state);
        }
        let checked = control.checked == Some(Check::On);
        if self.on.get_untracked() != checked {
            self.on.set(checked);
        }
        let group = self.group.borrow().clone();
        let key = if group.is_empty() {
            control.options.iter().find(|o| o.selected).map(|o| o.key)
        } else {
            group.iter().copied().find(|n| {
                page.control(*n)
                    .is_some_and(|c| c.checked == Some(Check::On))
            })
        };
        if !self.choosing.get() && self.key.get_untracked() != key {
            self.key.set(key);
        }
        if control.role == Role::Slider
            && let Some(n) = control.value.as_deref().and_then(|v| v.parse::<f64>().ok())
            && self.number.get_untracked() != n
        {
            self.number.set(n);
        }
    }
}

/// The page's check state as the widget's.
fn check_state(checked: Option<Check>) -> CheckState {
    match checked {
        Some(Check::On) => CheckState::On,
        Some(Check::Mixed) => CheckState::Mixed,
        _ => CheckState::Off,
    }
}

/// The line beside a text field for its draft's state.
fn status_of(state: &DraftState<String>) -> String {
    match state {
        DraftState::Clean => String::new(),
        DraftState::Dirty => "[muted]● edited · Enter applies[/]".into(),
        DraftState::Pending => "[muted]… applying[/]".into(),
        DraftState::Conflict { remote } => format!(
            "[b][warning]⚠ the page changed it to \"{}\" · Ctrl+R takes it[/][/]",
            markup(&crate::clean::truncate(remote, 30))
        ),
        DraftState::Failed(why) => format!("[error]✗ {}[/]", markup(why)),
    }
}

/// The control `node` of the page now.
fn control_of(page: &Option<std::sync::Arc<Page>>, node: NodeId) -> Option<Control> {
    page.as_ref()?.control(node).cloned()
}

/// Run `intent` on `node` now, guarded; refusals become a toast.
fn act(browser: Browser, web: &Rc<WebControl>, node: NodeId, intent: Intent, cx: &mut Ctx) {
    let page = browser.page.with_untracked(Clone::clone);
    let Some(page) = page else { return };
    let Some(control) = page.control(node) else {
        cx.toast("[error]That control is gone from the page.[/]");
        return;
    };
    web.pending.set(true);
    let web = web.clone();
    browser.act(control.binding(&page), intent, move |result, cx| {
        web.pending.set(false);
        if let Err(refusal) = result {
            browser.refused(&refusal, cx);
        }
        browser.refresh_controls();
    });
}

/// What the line beside a select says while it shows an option not
/// applied.
const CHOOSING: &str = "[muted]● Enter applies · Esc puts it back[/]";

/// Show option `key` in a select, not applying it: it is a choice to
/// apply when it is not the page's own (`applied`).
fn show_option(web: &WebControl, key: Option<NodeId>, applied: Option<NodeId>) {
    if web.key.get_untracked() != key {
        web.shown_writes.set(web.shown_writes.get() + 1);
        web.key.set(key);
    }
    let choosing = key != applied;
    web.choosing.set(choosing);
    web.status.set(if choosing {
        CHOOSING.into()
    } else {
        String::new()
    });
}

/// A key on a select (`node`), before the select has it: whether it was
/// used. Up and Down show the option before or after the one shown (a
/// disabled one passed by, staying at the ends), a letter the next that
/// starts with it; Enter applies the option shown, Esc puts the page's
/// back. With nothing shown to apply, Enter and Esc are the select's and
/// the box's own (its menu; closing).
fn choose_key(
    browser: Browser,
    web: &Rc<WebControl>,
    node: NodeId,
    key: rich_intuituive::interact::Key,
    cx: &mut Ctx,
) -> bool {
    use rich_intuituive::interact::KeyCode;
    if key.modifiers.ctrl || key.modifiers.alt {
        return false;
    }
    let Some(control) = browser.page.with_untracked(|p| control_of(p, node)) else {
        return false;
    };
    if control.disabled || web.pending.get() {
        return false;
    }
    let options = &control.options;
    let applied = options.iter().find(|o| o.selected).map(|o| o.key);
    let shown = web.key.get_untracked();
    let at = shown.and_then(|k| options.iter().position(|o| o.key == k));
    match key.code {
        KeyCode::Up | KeyCode::Down => {
            let order: Vec<usize> = if key.code == KeyCode::Down {
                (at.map_or(0, |a| a + 1)..options.len()).collect()
            } else {
                (0..at.unwrap_or(options.len())).rev().collect()
            };
            if let Some(&to) = order.iter().find(|&&i| !options[i].disabled) {
                show_option(web, Some(options[to].key), applied);
            }
            true
        }
        KeyCode::Char(c) if !c.is_whitespace() => {
            let c: String = c.to_lowercase().collect();
            let count = options.len();
            let from = at.map_or(0, |a| a + 1);
            let found = (0..count).map(|k| (from + k) % count).find(|&i| {
                !options[i].disabled && options[i].label.trim_start().to_lowercase().starts_with(&c)
            });
            match found {
                Some(to) => {
                    show_option(web, Some(options[to].key), applied);
                    true
                }
                None => false,
            }
        }
        KeyCode::Enter if web.choosing.get() => {
            web.choosing.set(false);
            web.status.set(String::new());
            if let Some(option) = shown {
                act(browser, web, node, Intent::Select { option }, cx);
            }
            true
        }
        KeyCode::Escape if web.choosing.get() => {
            show_option(web, applied, applied);
            true
        }
        _ => false,
    }
}

/// The widget of the controls `nodes` (one, or a group of radios).
pub fn web_widget(browser: Browser, nodes: Vec<NodeId>) -> Node {
    let Some(first) = nodes.first().copied() else {
        return label("");
    };
    let page = browser.page.with_untracked(Clone::clone);
    let Some(control) = control_of(&page, first) else {
        return label("");
    };
    let web = browser.web_control(&control);
    let disabled = move || {
        browser
            .page
            .with(|p| control_of(p, first).is_none_or(|c| c.disabled || c.readonly))
    };
    let name = markup(&control.name);
    let node = match control.role {
        Role::Button | Role::Tab | Role::MenuItem | Role::Link => {
            let web2 = web.clone();
            let face = move || {
                let name = browser.page.with(|p| {
                    control_of(p, first)
                        .map(|c| markup(&c.name))
                        .unwrap_or_default()
                });
                if name.is_empty() {
                    "button".to_string()
                } else {
                    name
                }
            };
            let button = mark(
                &web,
                stock_button(face, move |cx| {
                    act(browser, &web2, first, Intent::Click, cx)
                })
                .wrap_label(
                    browser
                        .effective_adapt()
                        .on(crate::adapt::Rule::WrapActionLabels),
                ),
            )
            .disabled_when(disabled)
            .auto();
            row([button, label("").flex(1)])
        }
        Role::CheckBox | Role::Switch => {
            let label = move || {
                browser.page.with(|p| {
                    control_of(p, first)
                        .map(|c| markup(&c.name))
                        .unwrap_or_default()
                })
            };
            let web2 = web.clone();
            if control.role == Role::Switch {
                on_write(web.on, move |on, cx| {
                    let now = browser.page.with_untracked(|p| control_of(p, first));
                    if now.is_some_and(|c| (c.checked == Some(Check::On)) != on)
                        && !web2.pending.get()
                    {
                        act(browser, &web2, first, Intent::Click, cx);
                    }
                });
                mark(&web, stock_switch(label, web.on)).disabled_when(disabled)
            } else {
                on_write(web.check, move |state, cx| {
                    let now = browser.page.with_untracked(|p| control_of(p, first));
                    // A click on a mixed box ticks it, in the page as here.
                    if now.is_some_and(|c| check_state(c.checked) != state) && !web2.pending.get() {
                        act(browser, &web2, first, Intent::Click, cx);
                    }
                });
                mark(&web, stock_checkbox(label, web.check)).disabled_when(disabled)
            }
        }
        Role::Radio => {
            let group = nodes.clone();
            web.group.replace(group.clone());
            let options = {
                let group = group.clone();
                move || {
                    browser.page.with(|p| {
                        group
                            .iter()
                            .filter_map(|n| control_of(p, *n))
                            .map(|c| {
                                let option = SelectOption::new(c.node, markup(&c.name));
                                if c.disabled {
                                    option.disabled("disabled")
                                } else {
                                    option
                                }
                            })
                            .collect()
                    })
                }
            };
            let checked = group
                .iter()
                .copied()
                .find(|n| control_of(&page, *n).is_some_and(|c| c.checked == Some(Check::On)));
            web.key.set(checked);
            let web2 = web.clone();
            on_write(web.key, move |key, cx| {
                let Some(target) = key else { return };
                let on = browser.page.with_untracked(|p| {
                    control_of(p, target).is_some_and(|c| c.checked == Some(Check::On))
                });
                if !on && !web2.pending.get() {
                    act(browser, &web2, target, Intent::Click, cx);
                }
            });
            let label = control.group.clone().unwrap_or_default();
            mark(&web, stock_radio(options, web.key))
                .label(&label)
                .disabled_when(disabled)
        }
        Role::ComboBox | Role::ListBox => {
            let options = move || {
                browser.page.with(|p| {
                    control_of(p, first)
                        .map(|c| {
                            c.options
                                .iter()
                                .map(|o| {
                                    let option = SelectOption::new(o.key, markup(&o.label));
                                    if o.disabled {
                                        option.disabled("disabled on the page")
                                    } else {
                                        option
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                })
            };
            let web2 = web.clone();
            on_write(web.key, move |key, cx| {
                // An option the arrows showed: nothing to apply yet.
                if web2.shown_writes.get() > 0 {
                    web2.shown_writes.set(web2.shown_writes.get() - 1);
                    return;
                }
                // Picked in the menu (or clicked): applied now.
                web2.choosing.set(false);
                web2.status.set(String::new());
                let Some(key) = key else { return };
                let Some(now) = browser.page.with_untracked(|p| control_of(p, first)) else {
                    return;
                };
                let Some(option) = now.options.iter().find(|o| o.key == key) else {
                    return;
                };
                if option.selected || web2.pending.get() {
                    return;
                }
                // The tab refuses a disabled option too, should one get here.
                act(
                    browser,
                    &web2,
                    first,
                    Intent::Select { option: option.key },
                    cx,
                );
            });
            let status = web.status;
            let web3 = web.clone();
            row([
                caption(&name),
                // As wide as a field, not the whole row: its arrow stays
                // near its value.
                mark(&web, stock_select(options, web.key))
                    .disabled_when(disabled)
                    // Its list takes the focus while open, and gives it back.
                    .on_blur(|_| CHOICE_MENU.with(|open| open.set(true)))
                    .on_focus(|_| CHOICE_MENU.with(|open| open.set(false)))
                    .flex(1)
                    .max_size(SELECT_CELLS),
                text(move || status.get()).flex(1),
            ])
            // Seen before the select: the keys that only show an option.
            .previews_keys()
            .on_any_key(move |cx, key| choose_key(browser, &web3, first, key, cx))
        }
        Role::Slider => {
            let (min, max) = (control.min.unwrap_or(0.0), control.max.unwrap_or(100.0));
            let step = control.step.unwrap_or(1.0);
            let web2 = web.clone();
            on_write(web.number, move |n, cx| {
                let now = browser.page.with_untracked(|p| control_of(p, first));
                let page_value = now
                    .and_then(|c| c.value)
                    .and_then(|v| v.parse::<f64>().ok());
                if page_value != Some(n) && !web2.pending.get() {
                    act(browser, &web2, first, Intent::SetRange(n), cx);
                }
            });
            row([
                caption(&name),
                mark(&web, stock_slider(web.number, min..=max.max(min), step))
                    .disabled_when(disabled)
                    .fixed(24),
                {
                    let number = web.number;
                    text(move || number.get().to_string()).auto()
                },
            ])
        }
        Role::TextBox | Role::SearchBox | Role::Password | Role::SpinButton => {
            let password = control.role == Role::Password;
            let web2 = web.clone();
            on_write(web.text, move |value, _| {
                let mut draft = web2.draft.borrow_mut();
                if *draft.draft() != value && draft.set(value).is_ok() {
                    let status = status_of(draft.state());
                    drop(draft);
                    web2.status.set(status);
                }
            });
            let web_submit = web.clone();
            let mut field = stock_input(web.text)
                .on_submit(move |_, cx| commit(browser, &web_submit, first, password, cx));
            if password {
                // Its value is never read back: what is typed shows masked.
                field = field.mask('•');
            }
            let web_reload = web.clone();
            let field = mark(&web, field)
                .disabled_when(disabled)
                .on_key("ctrl+r", move |_| {
                    let mut draft = web_reload.draft.borrow_mut();
                    draft.reload();
                    let value = draft.draft().clone();
                    drop(draft);
                    web_reload.text.set(value);
                    web_reload.status.set(String::new());
                })
                .flex(1);
            let status = web.status;
            // The label keeps its own width, so the field starts right
            // after it (and in one column with the form's other
            // controls); the field's state stands beside the field where
            // there is room, else under it.
            let field = grid([], [field, text(move || status.get()).auto()])
                .adaptive_columns(28, 2)
                .rows([Size::Auto])
                .gap(1);
            // A label that fits the caption's column shares the row with
            // its field. A longer one would take the row on a narrow
            // terminal and leave the field no columns: it stands on rows
            // of its own, the field under it at the full width.
            if rich::cells::cell_len(control.name.trim()) >= usize::from(CAPTION_CELLS) {
                column([label(name.clone()).auto(), field.auto()])
            } else {
                row([caption(&name), field.flex(1)])
            }
        }
    };
    // Link hints label widgets too: the hint of each control of the group.
    let rows = nodes.len().max(1) as u16;
    let tag = text(move || {
        browser.hints.with(|hints| {
            let Some(hints) = hints else {
                return String::new();
            };
            browser.page.with(|p| {
                let Some(page) = p else { return String::new() };
                hints
                    .labels
                    .iter()
                    .filter(|(_, i)| {
                        page.controls
                            .get(*i)
                            .is_some_and(|c| nodes.contains(&c.node))
                    })
                    .map(|(label, _)| format!("[hint]\\[{label}][/]"))
                    .collect()
            })
        })
    })
    .auto();
    let node = row([tag, node.flex(1)]).name(&format!("web-{first}"));
    if control.role.is_text()
        || matches!(
            control.role,
            Role::Button | Role::Tab | Role::MenuItem | Role::Link
        )
    {
        node.auto()
    } else {
        node.fixed(rows)
    }
}

/// The fewest cells a control's label takes: short labels (`Name`,
/// `Secret`) then end in one column, and their controls start in one. A
/// text field's label that does not fit them stands above its field.
const CAPTION_CELLS: u16 = 10;

/// The most cells a select takes in the reader.
const SELECT_CELLS: u16 = 40;

/// A control's label, before its widget.
fn caption(name: &str) -> Node {
    label(format!("{name} ")).auto().min_size(CAPTION_CELLS)
}

/// Keep `node`'s id as the widget to focus for its control.
fn mark(web: &WebControl, node: Node) -> Node {
    web.widget.set(Some(node.id()));
    node
}

/// Commit a text field's draft: the tab checks the page still holds the
/// value it was based on.
fn commit(browser: Browser, web: &Rc<WebControl>, node: NodeId, password: bool, cx: &mut Ctx) {
    let request = web.draft.borrow_mut().request();
    let commit = match request {
        Ok(commit) => commit,
        Err(why) => {
            cx.toast(format!("[warning]{}[/]", markup(&why)));
            return;
        }
    };
    web.status.set(status_of(&DraftState::Pending));
    let page = browser.page.with_untracked(Clone::clone);
    let Some(page) = page else { return };
    let Some(control) = page.control(node) else {
        return;
    };
    let value = commit.value.clone();
    let intent = Intent::SetValue {
        value: value.clone(),
        // A password's value is never read, so it has no base to check.
        base: (!password).then(|| commit.base.clone()),
    };
    let web = web.clone();
    let revision = control.state_revision;
    // A search box has one thing to say: Enter applies what was typed and
    // then presses Enter in the field, which the page takes as a search
    // (its form's submit, or its own key handler). Another field only
    // takes its value: a form of several fields is sent with its button,
    // not when the first field is filled.
    let search = control.role == Role::SearchBox;
    browser.act(control.binding(&page), intent, move |result, cx| {
        let mut draft = web.draft.borrow_mut();
        match result {
            Ok(()) => {
                draft.accept(value, revision);
                if search
                    && let Ok(enter) = rich_intuituive::interact::keymap::try_keys("enter")
                    && let Some(&enter) = enter.first()
                {
                    browser.send(crate::tab::Command::Key(enter));
                    // Its box, when it was opened from a hint, has done
                    // its work: the page it searched is under it.
                    if FIELD_POPUP.with(|open| open.replace(false)) {
                        cx.pop();
                    }
                }
            }
            Err(Refusal::Conflict { remote }) => draft.reject("conflict", Some(remote)),
            Err(other) => {
                browser.refused(&other, cx);
                draft.reject(other.to_string(), None)
            }
        }
        let status = status_of(draft.state());
        drop(draft);
        web.status.set(status);
    });
}

thread_local! {
    /// Whether a field's box is open over the page (a hint on a field
    /// opens one in the projection): a search box's Enter closes it.
    pub(crate) static FIELD_POPUP: Cell<bool> = const { Cell::new(false) };
    /// Whether the box of a control with no text of its own (a select,
    /// a slider) is open over the page: when the page is replaced under
    /// it (a select that sorts reloads the page), its control is gone, and
    /// it closes rather than show an empty value.
    pub(crate) static CHOICE_POPUP: Cell<bool> = const { Cell::new(false) };
    /// Whether a select's own list is open (the select gave its focus to
    /// it): over a select's box, a layer more to close with the box.
    pub(crate) static CHOICE_MENU: Cell<bool> = const { Cell::new(false) };
}

/// How a hint or a reason names a control.
pub fn name_of(control: &Control) -> String {
    describe(control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pages_value_in_a_conflict_is_text_never_markup() {
        for value in [
            "[@click=x]a",
            "[link=https://x.example]a",
            "[/]a",
            "a\\[b]\"",
        ] {
            let line = status_of(&DraftState::Conflict {
                remote: value.into(),
            });
            let text = rich::Text::from_markup(&line).unwrap();
            assert!(text.plain().contains(value), "{:?}", text.plain());
            // The line's own two styles and no other.
            assert_eq!(text.spans().len(), 2, "{value}: {:?}", text.spans());
        }
    }
}
