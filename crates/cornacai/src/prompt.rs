//! The one prompt every question uses: a permission, a command, a read of
//! a secret-looking file, a write with nothing accepted, a sign-in, a
//! restart, quitting. One layout (what is asked, then the options as a
//! list with the selection bar, then the keys, once) and one key set:
//! `y` allows once, `a` always, `n` denies, the arrows and Enter choose,
//! Esc denies.
//!
//! The safe choice has the focus when a prompt opens: Enter never grants
//! anything by default.

use std::rc::Rc;

use rich_acp::{PermissionOption, PermissionOptionKind};
use rich_intuituive::ModalOptions;
use rich_intuituive::prelude::*;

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
    /// What is asked, top to bottom: what will happen, where, why.
    pub body: Vec<Node>,
    /// Whether one of `body` takes the room left (a diff, a plan): the
    /// box is then as tall as it was opened.
    pub fills: bool,
    /// The options.
    pub choices: Vec<Choice>,
    /// Keys named after the usual ones in the hint row (console markup),
    /// or nothing.
    pub more_keys: String,
}

/// The prompt as a node, for a modal's builder. `pick` is called with the
/// choice's index on the app's thread; with `None` for Esc when no choice
/// denies.
pub(crate) fn prompt(spec: Prompt, pick: impl Fn(&mut Ctx, Option<usize>) + 'static) -> Node {
    let Prompt {
        title,
        mut body,
        fills,
        choices,
        more_keys,
    } = spec;
    let pick = Rc::new(pick);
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
        .fixed(count.max(1) as u16);
    body.push(label("").fixed(1));
    body.push(options);
    body.push(label("").fixed(1));
    body.push(keys_row(&more_keys).fixed(1));
    let column = column(body).padding(0, 1);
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
