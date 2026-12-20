//! The design language on one screen: the roles, the four levels, the
//! buttons, a field and a selected row, in whichever theme the app is in.
//!
//!     cargo run -p rs-rich-intuituive --example design
//!
//! Nothing here names a colour: every style is a role
//! (`intuituive::design::Role`), so the screen follows the theme.
//! `INTUITUIVE_THEME=tide-light` shows the light theme, and
//! `INTUITUIVE_COLORS=256` (or `16`) the forms for fewer colours. Tab
//! moves the focus, Alt+M opens a dialog, Alt+T shows a toast, Ctrl+Q
//! quits.

use intuituive::design::{Elevation, space};
use intuituive::prelude::*;
use intuituive::{ButtonVariant, Level, button};

/// A sample of a level: a caption over the node.
fn level(name: &str, note: &str, sample: Node) -> Node {
    column([
        label(format!("{name}\n[muted]{note}[/]")).fixed(2),
        sample.fixed(5),
    ])
    .flex(1)
}

fn levels() -> Node {
    row([
        level(
            "Base",
            "The page. No border.",
            label("\nBody text sits on the\npage."),
        ),
        level(
            "Surface",
            "A background step.",
            label("Sidebars, cards,\nfields.")
                .padding(space::SURFACE.0, space::SURFACE.1)
                .elevation(Elevation::Surface),
        ),
        level(
            "Raised panel",
            "A border, same ground.",
            label("A group with a name.\n[muted]Focus tints it.[/]").panel("Panel"),
        ),
        level(
            "Pop-up and modal",
            "Lifted: step and shadow.",
            label("Menus, prompts.\n[muted]alt+m opens one.[/]")
                .panel("Dialog")
                .border_style("focus")
                .title_style("popup.title")
                .elevation(Elevation::Popup),
        ),
    ])
    .gap(space::MEDIUM)
    .fixed(7)
}

fn controls() -> Node {
    let name = signal("tide_pool".to_string());
    let mail = signal("not-an-email".to_string());
    let selected = signal(1usize);
    row([
        column([
            label("Buttons").fixed(1),
            label("").fixed(1),
            row([
                button("Save", |cx| cx.notify(Level::Success, "Saved", "notes.md"))
                    .variant(ButtonVariant::Primary),
                button("Cancel", |_| {}),
                button("Delete", |_| {}).variant(ButtonVariant::Danger),
                button("Disabled", |_| {}).disabled_when(|| true),
            ])
            .gap(space::SMALL)
            .fixed(1),
            label("").fixed(1),
            label("[muted]One row tall. Only the main\naction is solid.[/]"),
        ])
        .flex(4),
        column([
            label("Fields").fixed(1),
            label("").fixed(1),
            input(name).name("name").autofocus().fixed(1),
            label("").fixed(1),
            input(mail)
                .validate(|text| (!text.contains('@')).then(|| "Enter an email address".into()))
                .fixed(2),
        ])
        .flex(3),
        column([
            label("Selection").fixed(1),
            label("").fixed(1),
            list(
                || {
                    vec![
                        "Inbox".into(),
                        "Drafts".into(),
                        "Sent".into(),
                        "Archive".into(),
                    ]
                },
                selected,
            )
            .fixed(4),
        ])
        .flex(3),
    ])
    .gap(space::LARGE)
    .fixed(8)
}

fn roles() -> Node {
    label(
        "[text]text[/]  [muted]muted[/]  [faint]faint[/]  [primary]primary[/]  [accent]accent[/]  \
         [success]success[/]  [warning]warning[/]  [error]error[/]  [link]link[/]\n\
         [on background] background [/][on surface] surface [/][on panel] panel [/]\
         [on boost] boost [/][selection] selection [/][solid] solid [/]\
         [on diff-added] added [/][on diff-removed] removed [/]",
    )
    .fixed(2)
}

fn main() -> std::io::Result<()> {
    App::new(|| {
        column([
            label("[b]intuiTUIve design[/]  [muted]roles, levels, controls[/]").fixed(1),
            label("").fixed(1),
            roles(),
            label("").fixed(1),
            levels(),
            label("").fixed(1),
            controls(),
            label("").flex(1),
            label(
                "[key]tab[/] [muted]focus[/]  [key]alt+m[/] [muted]dialog[/]  [key]alt+t[/] \
                 [muted]toast[/]  [key]ctrl+q[/] [muted]quit[/]",
            )
            .fixed(1),
        ])
        .padding(space::SURFACE.0, space::SURFACE.1)
        .bind("alt+m", "dialog", |cx| {
            cx.confirm(
                "Delete notes.md?",
                "It cannot be undone.",
                Vec::new(),
                |_| {},
            );
        })
        .on_key("alt+t", |cx| {
            cx.notify(Level::Info, "Synced", "3 files are up to date")
        })
        .on_key("ctrl+q", |cx| cx.quit())
    })
    .title("intuiTUIve design")
    .run()
}
