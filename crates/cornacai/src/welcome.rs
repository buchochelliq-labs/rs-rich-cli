//! What an empty session shows: what Cornacai is connected to and what
//! to do next, so the first screen is not blank.
//!
//! [`empty_state`] is the generic shape (a head, then keys and what they
//! do, centred in the room): kept behind one small function so a
//! built-in empty state of intuiTUIve can take its place.

use std::path::Path;

use rich_intuituive::prelude::*;
use rich_intuituive::{Justify, spinner};

use crate::app::{Link, Ui};
use crate::clean::markup;
use crate::session::Session;

/// A screen with nothing to show yet: `head` (console markup, read
/// again when a signal it reads changes), a spinner beside it while
/// `busy`, then `hints` (a key, and what it does), centred in the room.
pub(crate) fn empty_state(
    head: impl Fn() -> String + 'static,
    busy: impl Fn() -> bool + 'static,
    hints: impl Fn() -> Vec<(String, String)> + 'static,
) -> Node {
    let keys = text(move || {
        let hints = hints();
        let width = hints
            .iter()
            .map(|(key, _)| key.chars().count())
            .max()
            .unwrap_or(0);
        hints
            .iter()
            .map(|(key, what)| {
                let pad = " ".repeat(width - key.chars().count());
                format!("[b]{}[/]{pad}   [muted]{what}[/]", markup(key))
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let wait = row([
        spinner("dots").fixed(2),
        label("[muted]one moment[/]").auto(),
    ])
    .fixed(1)
    .shown_when(busy);
    let block = column([text(head).auto(), wait, label("").fixed(1), keys.auto()]).auto();
    column([row([block.auto()]).justify(Justify::Center).auto()]).justify(Justify::Center)
}

/// The welcome of session `s`: Cornacai and its version, the agent (or
/// that it is still starting), the workspace and the mode, then the
/// first things to press.
pub(crate) fn welcome(ui: Ui, s: Session, cwd: &Path) -> Node {
    let workspace = markup(&crate::app::workspace_name(cwd));
    let connecting = move || match ui.link.get() {
        Link::Starting | Link::Restarting => true,
        Link::Ready => s.id.with(Option::is_none),
        Link::Lost(_) => false,
    };
    let head = move || {
        let agent = match ui.link.get() {
            Link::Starting => "[muted]starting the agent…[/]".to_string(),
            Link::Restarting => "[muted]restarting the agent…[/]".to_string(),
            Link::Lost(_) => {
                "[b][error]the agent is not connected[/][/] [muted]· Ctrl+R starts it again[/]"
                    .to_string()
            }
            Link::Ready if s.id.with(Option::is_none) => {
                format!("{} [muted]· opening a session…[/]", markup(&ui.agent.get()))
            }
            Link::Ready => match s.mode_name() {
                Some(mode) => format!(
                    "{} [muted]· mode[/] {}",
                    markup(&ui.agent.get()),
                    markup(&mode)
                ),
                None => markup(&ui.agent.get()),
            },
        };
        format!(
            "[b]Cornacai[/] [muted]{}[/]\n{agent}\n[muted]in[/] {workspace}",
            env!("CARGO_PKG_VERSION")
        )
    };
    let hints = move || {
        let mut hints = vec![
            (
                "enter".to_string(),
                "send what you typed to the agent".to_string(),
            ),
            ("@".to_string(), "name a file of the workspace".to_string()),
        ];
        if s.commands.with(|c| !c.is_empty()) {
            hints.push(("/".to_string(), "one of the agent's commands".to_string()));
        }
        if s.modes.with(|m| m.len() > 1) {
            hints.push(("shift+tab".to_string(), "change the mode".to_string()));
        }
        hints.push((
            "ctrl+t".to_string(),
            "a shell beside the conversation".to_string(),
        ));
        hints.push(("? or f1".to_string(), "every key".to_string()));
        hints
    };
    empty_state(head, connecting, hints)
}
