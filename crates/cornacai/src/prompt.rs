//! The one prompt every question uses: a permission, a command, a read of
//! a secret-looking file, a write with nothing accepted, a sign-in, a
//! restart, quitting. One layout (what is asked, then the options as a
//! list with the selection bar, then the keys, once) and one key set:
//! `y` allows once, `a` always, `n` denies, the arrows and Enter choose,
//! Esc denies.
//!
//! The safe choice has the focus when a prompt opens: Enter never grants
//! anything by default. Nor can anything be allowed before all of what is
//! asked was on screen: a question longer than the screen scrolls, with
//! what must not be missed (a warning, the options, how much is not shown)
//! kept in view.

use std::rc::Rc;

use rich_acp::{PermissionOption, PermissionOptionKind};
use rich_intuituive::prelude::*;
use rich_intuituive::screen::Rect;
use rich_intuituive::widget::{Canvas, DrawCx, MeasureCx, Widget, widget};
use rich_intuituive::{Axis, ModalOptions};

use crate::app::PROMPT_GUARD;
use crate::clean::markup;

/// One option of a prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    /// The key that picks it: `y`, `a`, `n`, or a digit.
    pub key: String,
    /// What it is called (console markup).
    pub label: String,
    /// What picking it does, in a few words (console markup); may be empty.
    pub note: String,
    /// Whether picking it lets something happen: a command run, a file
    /// read or written, a change accepted. Such a choice never has the
    /// focus when the prompt opens.
    pub grants: bool,
}

impl Choice {
    /// A choice that lets something happen.
    pub(crate) fn grant(key: &str, label: impl Into<String>, note: impl Into<String>) -> Choice {
        Choice {
            key: key.to_string(),
            label: label.into(),
            note: note.into(),
            grants: true,
        }
    }

    /// A choice that lets nothing happen: a refusal, "not now", "go back".
    pub(crate) fn safe(key: &str, label: impl Into<String>, note: impl Into<String>) -> Choice {
        Choice {
            key: key.to_string(),
            label: label.into(),
            note: note.into(),
            grants: false,
        }
    }
}

/// The choice that has the focus when a prompt opens: the first that
/// grants nothing; the first of all when every one grants.
pub(crate) fn initial_choice(choices: &[Choice]) -> usize {
    choices.iter().position(|c| !c.grants).unwrap_or(0)
}

/// The choice Esc picks: the one keyed `n`, else the first that grants
/// nothing.
pub(crate) fn escape_choice(choices: &[Choice]) -> Option<usize> {
    choices
        .iter()
        .position(|c| c.key == "n")
        .or_else(|| choices.iter().position(|c| !c.grants))
}

/// An agent's permission options as choices: the first "allow once" is
/// `y`, the first "allow always" `a`, the first "reject once" `n`; any
/// other takes its place in the list as a digit. `note` says what an
/// option of a kind does.
pub(crate) fn permission_choices(
    options: &[PermissionOption],
    note: impl Fn(&PermissionOptionKind) -> &'static str,
) -> Vec<Choice> {
    let mut taken: Vec<&str> = Vec::new();
    options
        .iter()
        .enumerate()
        .map(|(i, option)| {
            let letter = match option.kind {
                PermissionOptionKind::AllowOnce => Some("y"),
                PermissionOptionKind::AllowAlways => Some("a"),
                PermissionOptionKind::RejectOnce => Some("n"),
                _ => None,
            }
            .filter(|l| !taken.contains(l));
            let key = match letter {
                Some(letter) => {
                    taken.push(letter);
                    letter.to_string()
                }
                None => (i + 1).to_string(),
            };
            Choice {
                key,
                label: markup(&option.name),
                note: note(&option.kind).to_string(),
                grants: option.kind.allows(),
            }
        })
        .collect()
}

/// The most options listed at once; more scroll.
const OPTION_ROWS: usize = 10;

/// How a prompt's box opens: over a dimmed screen, taking no key for
/// [`PROMPT_GUARD`] (what was being typed below does not answer it).
pub(crate) fn modal() -> ModalOptions {
    ModalOptions::new()
        .backdrop("dim")
        .input_guard(PROMPT_GUARD)
}

/// A prompt box's width: most of a narrow terminal, and no wider than
/// `most` columns on a wide one.
pub(crate) fn width(most: u16) -> Size {
    let (columns, _) = crate::app::screen_size_untracked();
    Size::Fixed(most.min(columns.saturating_sub(4)).max(20).min(columns))
}

/// A prompt box's height for content `rows` tall: no taller than the
/// terminal has room for.
pub(crate) fn height(rows: usize) -> Size {
    let (_, screen) = crate::app::screen_size_untracked();
    // In a tall terminal the box keeps clear of the prompt editor below
    // it; in a short one what it shows matters more than that.
    let most = if screen >= 36 {
        screen - 12
    } else {
        screen.saturating_sub(4).max(screen.min(10))
    };
    Size::Fixed(rows.min(usize::from(most)).max(8) as u16)
}

/// What a prompt shows.
pub(crate) struct Prompt {
    /// The box's title: who asks what ("The agent wants to run a command").
    pub title: String,
    /// Kept in view above what is asked: that the prompt no longer asks.
    pub head: Option<Node>,
    /// What is asked, top to bottom: what will happen, where, why. Taller
    /// than the room for it, it scrolls, and a choice that grants waits
    /// until its end was shown.
    pub body: Vec<Node>,
    /// Kept in view below what is asked: warnings, in a few short lines
    /// whatever the agent sent.
    pub foot: Vec<Node>,
    /// Whether one of `body` takes the room left (a diff, a plan, each
    /// [`at_least`]): the box is then as tall as it was opened.
    pub fills: bool,
    /// The options.
    pub choices: Vec<Choice>,
    /// Keys named after the usual ones in the hint row (console markup),
    /// or nothing.
    pub more_keys: String,
}

/// The most rows a [`scroll`] shows of its content: a question at least this
/// tall cannot be shown whole, and so cannot be granted.
const SCROLLED_ROWS: u16 = 4000;

/// How much of what is asked has been on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reach {
    /// The rows of it above and below the ones in view.
    above: u16,
    below: u16,
    /// The rows in view.
    view: u16,
    /// Whether its last row was in view, now or before.
    read: bool,
    /// Whether it is too tall to be shown whole.
    endless: bool,
}

/// What is asked, in a [`scroll`], measured as it is laid out: `reach` says
/// how much of it has been on screen.
struct Reading {
    view: Node,
    offset: Signal<u16>,
    reach: Signal<Reach>,
}

impl Widget for Reading {
    fn name(&self) -> &'static str {
        "reading"
    }

    fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, height: u16) -> u16 {
        cx.measure(&self.view, axis, width, height)
    }

    fn children(&self) -> &[Node] {
        std::slice::from_ref(&self.view)
    }

    fn layout(&mut self, cx: &MeasureCx, rect: Rect) -> Vec<Rect> {
        let tall = |width| cx.measure(&self.view, Axis::Vertical, width, 0);
        let mut rows = tall(rect.width);
        if rows > rect.height {
            // The scrollbar takes a column.
            rows = tall(rect.width.saturating_sub(1).max(1));
        }
        let most = rows.saturating_sub(rect.height);
        let above = self.offset.get().min(most);
        let before = self.reach.get_untracked();
        let endless = rows >= SCROLLED_ROWS;
        let now = Reach {
            above,
            below: most - above,
            view: rect.height,
            read: before.read || (above == most && !endless && (rect.height > 0 || rows == 0)),
            endless,
        };
        if now != before {
            self.reach.set(now);
        }
        vec![rect]
    }

    fn draw(&mut self, _cx: &mut DrawCx, _canvas: &mut Canvas) {}
}

/// `node`, which scrolls by itself (a diff, a plan), as part of a
/// [`Prompt::body`]: it takes the room left, and asks for `rows` of it at
/// the least, or as many as it has.
pub(crate) fn at_least(rows: u16, node: Node) -> Node {
    struct AtLeast(u16, Node);
    impl Widget for AtLeast {
        fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, height: u16) -> u16 {
            let natural = cx.measure(&self.1, axis, width, height);
            match (axis, height) {
                (Axis::Vertical, 0) => natural.min(self.0),
                _ => natural,
            }
        }
        fn children(&self) -> &[Node] {
            std::slice::from_ref(&self.1)
        }
        fn layout(&mut self, _cx: &MeasureCx, rect: Rect) -> Vec<Rect> {
            vec![rect]
        }
        fn draw(&mut self, _cx: &mut DrawCx, _canvas: &mut Canvas) {}
    }
    widget(AtLeast(rows, node)).flex(1)
}

/// `options`, which have the focus, scrolling what is asked with the keys
/// that scroll, while there is more of it than fits.
fn scrolls(options: Node, reach: Signal<Reach>, offset: Signal<u16>) -> Node {
    let mut node = column([options]).auto().previews_keys();
    for key in ["pageup", "pagedown", "home", "end"] {
        node = node.on_key(key, move |cx| {
            let r = reach.get_untracked();
            let (above, most) = (i32::from(r.above), i32::from(r.above + r.below));
            if most == 0 {
                return cx.pass_key();
            }
            let page = i32::from(r.view.max(2) - 1);
            let to = match key {
                "pageup" => above - page,
                "pagedown" => above + page,
                "home" => 0,
                _ => most,
            };
            offset.set(to.clamp(0, most) as u16);
        });
    }
    node
}

/// The row between what is asked and the options: blank while all of it is
/// in view, else how much is not. `early` once an allowing choice was tried
/// before the end was shown.
fn reach_row(reach: Signal<Reach>, early: Signal<bool>) -> Node {
    text(move || {
        let r = reach.get();
        let lines = |n: u16| if n == 1 { "line" } else { "lines" };
        let keys = "[key_hints.key]PgDn[/] [key_hints.key]End[/] [key_hints.desc]scroll[/]";
        match r {
            Reach { endless: true, .. } => {
                "[b][warning]Too long to show whole:[/][/] it can only be refused".to_string()
            }
            Reach { below: 0, above: 0, .. } => String::new(),
            Reach { below: 0, above, .. } => format!("[muted]▲ {above} {} above[/]", lines(above)),
            Reach { below, read: true, .. } => {
                format!("[muted]▼ {below} more {} below[/]   {keys}", lines(below))
            }
            Reach { below, .. } => {
                let role = if early.get() { "error" } else { "warning" };
                format!(
                    "[b][{role}]▼ {below} more {} below[/][/]   {keys}   [muted]read to the end to allow[/]",
                    lines(below)
                )
            }
        }
    })
    .fixed(1)
}

/// The prompt as a node, for a modal's builder. `pick` is called with the
/// choice's index on the app's thread; with `None` for Esc when no choice
/// denies.
pub(crate) fn prompt(spec: Prompt, pick: impl Fn(&mut Ctx, Option<usize>) + 'static) -> Node {
    let Prompt {
        title,
        head,
        body,
        foot,
        fills,
        choices,
        more_keys,
    } = spec;
    let (reach, early) = (
        signal(Reach {
            // Nothing to read: nothing to wait for (and nothing laid out).
            read: body.is_empty(),
            ..Reach::default()
        }),
        signal(false),
    );
    let least = u16::from(!body.is_empty());
    let offset = signal(0u16);
    let pick = {
        let grants: Vec<bool> = choices.iter().map(|c| c.grants).collect();
        // Nothing is allowed before all of what is asked was on screen.
        Rc::new(move |cx: &mut Ctx, choice: Option<usize>| {
            let granting = choice.and_then(|i| grants.get(i)) == Some(&true);
            if granting && !reach.get_untracked().read {
                return early.set(true);
            }
            pick(cx, choice)
        })
    };
    let selected = signal(initial_choice(&choices));
    let rows: Vec<String> = {
        let keys = choices.iter().map(|c| c.key.chars().count()).max();
        let width = keys.unwrap_or(1);
        choices
            .iter()
            .map(|c| {
                let pad = " ".repeat(width.saturating_sub(c.key.chars().count()));
                let note = match c.note.as_str() {
                    "" => String::new(),
                    note => format!("  [muted]{note}[/]"),
                };
                format!(
                    "[key_hints.key]{}[/]{pad}  {}{note}",
                    markup(&c.key),
                    c.label
                )
            })
            .collect()
    };
    let count = choices.len();
    let options = list(move || rows.clone(), selected)
        // The bar of the design language: the theme gives it its colour.
        .symbol("▌ ")
        .name("prompt.options")
        .autofocus()
        // An agent offering more than fit scrolls them.
        .fixed(count.clamp(1, OPTION_ROWS) as u16);
    let asked = column(body);
    let asked = if fills { asked } else { asked.auto() };
    let mut parts: Vec<Node> = head.into_iter().collect();
    parts.push(
        widget(Reading {
            view: scroll_with(asked, offset).no_focus(),
            offset,
            reach,
        })
        .flex(1)
        .min_size(least),
    );
    parts.extend(foot);
    parts.push(reach_row(reach, early));
    parts.push(scrolls(options, reach, offset));
    parts.push(label("").fixed(1));
    parts.push(keys_row(&more_keys).fixed(1));
    let column = column(parts).padding(0, 1);
    let column = if fills { column } else { column.auto() };
    let mut root = column.panel(&title).on_key("enter", {
        let pick = pick.clone();
        move |cx| pick(cx, Some(selected.get_untracked()))
    });
    {
        let (pick, deny) = (pick.clone(), escape_choice(&choices));
        root = root.on_key("escape", move |cx| pick(cx, deny));
    }
    for (i, choice) in choices.iter().enumerate() {
        let by_key = pick.clone();
        root = root.on_key(&choice.key, move |cx| by_key(cx, Some(i)));
        // Its place in the list answers too, as it always has.
        let digit = (i + 1).to_string();
        if i < 9 && !choices.iter().any(|c| c.key == digit) {
            let pick = pick.clone();
            root = root.on_key(&digit, move |cx| pick(cx, Some(i)));
        }
    }
    root
}

/// The keys, said once: until the prompt takes keys, that it does not yet.
fn keys_row(more: &str) -> Node {
    let ready = signal(false);
    let _ = rich_intuituive::after(PROMPT_GUARD, move |_| ready.set(true));
    let more = match more {
        "" => String::new(),
        more => format!("   {more}"),
    };
    let keys = format!(
        "[key_hints.key]↑↓[/] [key_hints.desc]choose[/]   [key_hints.key]enter[/] \
         [key_hints.desc]confirm[/]   [key_hints.key]esc[/] [key_hints.desc]deny[/]{more}"
    );
    text(move || {
        if ready.get() {
            keys.clone()
        } else {
            "[muted]Keys in a moment: what was typed before this opened is not taken.[/]"
                .to_string()
        }
    })
}

/// A hint for [`Prompt::more_keys`]: `key` and what it does.
pub(crate) fn key_hint(key: &str, what: &str) -> String {
    format!("[key_hints.key]{key}[/] [key_hints.desc]{what}[/]")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(id: &str, kind: &str) -> PermissionOption {
        serde_json::from_value(serde_json::json!({"optionId": id, "name": id, "kind": kind}))
            .unwrap()
    }

    #[test]
    fn the_usual_options_take_y_a_and_n_and_the_rest_a_digit() {
        let options = [
            option("once", "allow_once"),
            option("always", "allow_always"),
            option("no", "reject_once"),
            option("never", "reject_always"),
            option("again", "allow_once"),
        ];
        let choices = permission_choices(&options, |_| "");
        let keys: Vec<&str> = choices.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["y", "a", "n", "4", "5"]);
        assert!(choices[0].grants && choices[1].grants && choices[4].grants);
        assert!(!choices[2].grants && !choices[3].grants);
    }

    #[test]
    fn the_safe_choice_has_the_focus_and_esc_denies() {
        let choices = permission_choices(
            &[
                option("once", "allow_once"),
                option("always", "allow_always"),
                option("no", "reject_once"),
            ],
            |_| "",
        );
        assert_eq!(initial_choice(&choices), 2);
        assert_eq!(escape_choice(&choices), Some(2));
        // Every option allows: Esc picks none of them.
        let all = permission_choices(&[option("once", "allow_once")], |_| "");
        assert_eq!(initial_choice(&all), 0);
        assert_eq!(escape_choice(&all), None);
        // A refusal that is not keyed `n` still takes Esc.
        let never = permission_choices(
            &[
                option("once", "allow_once"),
                option("never", "reject_always"),
            ],
            |_| "",
        );
        assert_eq!(initial_choice(&never), 1);
        assert_eq!(escape_choice(&never), Some(1));
    }
}
