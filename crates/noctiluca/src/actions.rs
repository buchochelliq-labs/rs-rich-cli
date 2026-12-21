//! The action registry: one list of what Noctiluca can do. The keys, the
//! link hints, site keys and the F1 overlay all run actions from it, and
//! each checks the action is available when it runs.
//!
//! Keys are not a system of Noctiluca's own. Each action is a binding of a
//! `rich_interact::keymap::Keymap` (context `noctiluca`), rebound from the
//! config's `[keys]` through that crate's `Overrides` (`Keymap::apply`),
//! and bound on the app with intuiTUIve's `Node::bind` and
//! `Node::bind_sequence`.

use rich_intuituive::interact::Key;
use rich_intuituive::interact::keymap::{Binding, Keymap, Overrides, try_keys};

use crate::config::Preset;

/// The keymap context of Noctiluca's actions: `noctiluca.hints`.
pub const CONTEXT: &str = "noctiluca";

/// An action Noctiluca can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    /// Its id, for config files and site keys: `hints`, `scroll.down`.
    pub id: &'static str,
    /// What it does, for people.
    pub label: &'static str,
    /// Its group in the overlay.
    pub section: &'static str,
    /// Its keys in the vim-like set and in the plain set; a space in a
    /// set's keys that `sequence` marks is a sequence (`g t`), else it
    /// separates alternatives.
    pub vim: &'static str,
    /// The keys in the plain set (`vim`'s twin).
    pub plain: &'static str,
    /// Whether a space in `vim` or `plain` separates the keys of a sequence (`g
    /// t`) rather than alternatives.
    pub sequence: bool,
}

const fn action(
    id: &'static str,
    label: &'static str,
    section: &'static str,
    vim: &'static str,
    plain: &'static str,
) -> Action {
    Action {
        id,
        label,
        section,
        vim,
        plain,
        sequence: false,
    }
}

const fn sequence(
    id: &'static str,
    label: &'static str,
    section: &'static str,
    vim: &'static str,
    plain: &'static str,
) -> Action {
    Action {
        id,
        label,
        section,
        vim,
        plain,
        sequence: true,
    }
}

/// Every action, in the overlay's order.
pub const ACTIONS: &[Action] = &[
    action(
        "open",
        "Open an address, a keyword or a search",
        "go",
        "o",
        "ctrl+o",
    ),
    action("open_tab", "Open in a new tab", "go", "O", "ctrl+t"),
    action(
        "address",
        "Edit this page's address",
        "go",
        "ctrl+l",
        "ctrl+l f6",
    ),
    action(
        "hints",
        "Link hints: follow a link or use a control",
        "go",
        "f",
        "alt+h",
    ),
    action("back", "Back", "go", "H", "alt+left"),
    action("forward", "Forward", "go", "L", "alt+right"),
    action("reload", "Reload", "go", "R", "ctrl+r f5"),
    sequence("tab.next", "Next tab", "go", "g t", "ctrl+pagedown"),
    sequence("tab.previous", "Previous tab", "go", "g T", "ctrl+pageup"),
    sequence("tab.close", "Close this tab", "go", "g x", "ctrl+w"),
    sequence(
        "tab.reopen",
        "Reopen the tab closed last",
        "go",
        "g u",
        "alt+u",
    ),
    sequence("tabs", "Tabs", "go", "g l", "alt+t"),
    action("find", "Find in page", "page", "/", "ctrl+f"),
    action("find.next", "Next match", "page", "n", "f3"),
    action("find.previous", "Previous match", "page", "N", "shift+f3"),
    action("scroll.down", "Scroll down", "page", "j down", "down"),
    action("scroll.up", "Scroll up", "page", "k up", "up"),
    action(
        "page.down",
        "Page down",
        "page",
        "space pagedown ctrl+d",
        "pagedown space",
    ),
    action("page.up", "Page up", "page", "pageup ctrl+u", "pageup"),
    sequence("top", "To the top", "page", "g g", "home"),
    action("bottom", "To the bottom", "page", "G", "end"),
    action("reader", "Reader mode on or off", "view", "r", "alt+r"),
    action(
        "adapt",
        "Adapted or faithful projection (terminal adaptations on or off)",
        "view",
        "a",
        "alt+a",
    ),
    action(
        "descriptions",
        "Picture descriptions on or off: alt text under pictures that are drawn",
        "view",
        "D",
        "alt+d",
    ),
    action(
        "view.pixels",
        "Pixel view or projection: the page as pixels, or as terminal text",
        "view",
        "alt+x",
        "alt+x",
    ),
    action(
        "log.older",
        "Scroll the live log up (it holds still)",
        "view",
        "{",
        "alt+pageup",
    ),
    action(
        "log.newer",
        "Scroll the live log down (at its end it follows again)",
        "view",
        "}",
        "alt+pagedown",
    ),
    action(
        "shelf.previous",
        "Page the shelf in view back (a sideways row: ‹ 1–3 of 12 ›)",
        "view",
        "<",
        "<",
    ),
    action(
        "shelf.next",
        "Page the shelf in view on (Chrome scrolls it, so its items load)",
        "view",
        ">",
        ">",
    ),
    action(
        "media.play_pause",
        "Play or pause the media",
        "media",
        "p",
        "alt+p",
    ),
    action(
        "media.mute",
        "Mute or unmute the media",
        "media",
        "alt+m",
        "alt+m",
    ),
    action(
        "media.seek_back",
        "Back five seconds in the media",
        "media",
        "[",
        "ctrl+left",
    ),
    action(
        "media.seek_forward",
        "On five seconds in the media",
        "media",
        "]",
        "ctrl+right",
    ),
    action(
        "media.theatre",
        "Theatre mode: the video fills the page area",
        "media",
        "F",
        "f11",
    ),
    action("media.volume_up", "Volume up", "media", "+", "alt+up"),
    action("media.volume_down", "Volume down", "media", "-", "alt+down"),
    action(
        "media.freeze",
        "Freeze or resume moving pictures",
        "media",
        "f4",
        "f4",
    ),
    action("bookmark", "Bookmark this page", "keep", "m", "ctrl+d"),
    action("bookmarks", "Bookmarks", "keep", "M", "ctrl+b"),
    sequence(
        "history",
        "History: search the pages visited",
        "keep",
        "g h",
        "ctrl+y",
    ),
    action(
        "site.bind",
        "Bind a key on this site…",
        "keep",
        "ctrl+k",
        "ctrl+k",
    ),
    action("site.keys", "Site shortcuts…", "keep", "K", "ctrl+shift+k"),
    action(
        "agent.send",
        "Send an element to the agent: pick it with a hint",
        "keep",
        "ctrl+g",
        "ctrl+g",
    ),
    action("actions", "Actions (this list)", "help", "f1", "f1"),
    action(
        "page.labels",
        "Read complete action labels",
        "help",
        "shift+f1",
        "shift+f1",
    ),
    action(
        "about",
        "About: version and the active adaptations",
        "help",
        "?",
        "alt+i",
    ),
    action("quit", "Quit", "help", "q", "ctrl+q"),
];

/// The action with this id.
pub fn get(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// The keymap for `preset`, with `overrides` (`action = "keys"` pairs, the
/// config's `[keys]`) applied. An override that names no action, or no
/// key, is a warning.
pub fn keymap(preset: Preset, overrides: &[(String, String)]) -> (Keymap, Vec<String>) {
    let mut keymap = Keymap::new(CONTEXT);
    for action in ACTIONS {
        let names = match preset {
            Preset::Vim => action.vim,
            Preset::Plain => action.plain,
        };
        let keys = try_keys(names).unwrap_or_default();
        let binding = if action.sequence && names.contains(' ') {
            Binding::sequence(CONTEXT, action.id, keys, action.label)
        } else {
            Binding::new(CONTEXT, action.id, keys, action.label)
        };
        keymap.add(binding);
    }
    let mut warnings = Vec::new();
    let mut pairs = Vec::new();
    for (id, keys) in overrides {
        if get(id).is_none() {
            warnings.push(format!("keys.{id}: no such action"));
            continue;
        }
        // `none` unbinds, as in rs-rich-interact's keymap files; so does
        // an empty string.
        let keys = if keys.trim().eq_ignore_ascii_case("none") {
            ""
        } else {
            keys.as_str()
        };
        // A key name that is not one skips only its own line.
        if let Err(error) = try_keys(keys) {
            let name = error.name().unwrap_or(keys);
            warnings.push(format!("keys.{id}: {name:?} is not a key"));
            continue;
        }
        pairs.push((format!("{CONTEXT}.{id}"), keys.to_string()));
    }
    match Overrides::from_pairs(pairs) {
        Ok(overrides) => keymap.apply(&overrides),
        Err(e) => warnings.push(format!("keys: {e}")),
    }
    (keymap, warnings)
}

/// The keys of `action` in `keymap`, as intuiTUIve's bindings take them
/// (`"j down"`), and whether they are a sequence.
pub fn keys_of(keymap: &Keymap, action: &str) -> Option<(String, bool)> {
    let binding = keymap.bindings().into_iter().find(|b| b.action == action)?;
    if binding.keys.is_empty() {
        return None;
    }
    let names = binding
        .keys
        .iter()
        .map(Key::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    // A rebound sequence action whose override is one key is a key.
    Some((names, binding.sequence && binding.keys.len() > 1))
}

/// How the key row and `noctiluca keys` show an action's keys: `j/down`,
/// and a sequence as one word, `gt`, as the F1 list shows it (two keys
/// written apart beside what they do read as two hints).
pub fn keys_label(keymap: &Keymap, action: &str) -> String {
    keymap
        .bindings()
        .into_iter()
        .find(|b| b.action == action)
        .map(|b| {
            if b.sequence && b.keys.len() > 1 {
                b.hint()
            } else {
                b.keys_label()
            }
        })
        .unwrap_or_default()
}

/// The action `key` runs in `keymap`, if it runs one by itself (not as
/// part of a sequence).
pub fn action_for(keymap: &Keymap, key: Key) -> Option<String> {
    keymap
        .bindings()
        .into_iter()
        .find(|b| !(b.sequence && b.keys.len() > 1) && b.keys.contains(&key))
        .map(|b| b.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presets_bind_every_action() {
        for preset in [Preset::Vim, Preset::Plain] {
            let (keymap, warnings) = keymap(preset, &[]);
            assert!(warnings.is_empty());
            for action in ACTIONS {
                assert!(
                    keys_of(&keymap, action.id).is_some(),
                    "{} in {preset:?}",
                    action.id
                );
            }
        }
        let (vim, _) = keymap(Preset::Vim, &[]);
        assert_eq!(keys_of(&vim, "tab.next"), Some(("g t".into(), true)));
        assert_eq!(keys_of(&vim, "scroll.down"), Some(("j down".into(), false)));
        assert_eq!(action_for(&vim, Key::char('f')).as_deref(), Some("hints"));
        assert_eq!(action_for(&vim, Key::char('g')), None);
    }

    #[test]
    fn the_config_rebinds_and_warns() {
        let (keymap, warnings) = keymap(
            Preset::Vim,
            &[
                ("hints".into(), "ctrl+g".into()),
                ("fly".into(), "x".into()),
            ],
        );
        assert_eq!(keys_label(&keymap, "hints"), "ctrl+g");
        assert_eq!(action_for(&keymap, Key::char('f')), None);
        assert_eq!(warnings, ["keys.fly: no such action"]);
        let (_, warnings) = super::keymap(Preset::Vim, &[("hints".into(), "nokey".into())]);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn none_unbinds_and_a_bad_key_skips_only_its_line() {
        let (keymap, warnings) = keymap(
            Preset::Vim,
            &[
                ("hints".into(), "none".into()),
                ("find".into(), "nokey".into()),
                ("reader".into(), "ctrl+g".into()),
                ("quit".into(), "".into()),
            ],
        );
        assert_eq!(warnings, [r#"keys.find: "nokey" is not a key"#]);
        assert_eq!(keys_of(&keymap, "hints"), None);
        assert_eq!(keys_of(&keymap, "quit"), None);
        assert_eq!(action_for(&keymap, Key::char('f')), None);
        // The bad line leaves its action on the preset's keys, and the
        // lines after it still apply.
        assert_eq!(keys_label(&keymap, "find"), "/");
        assert_eq!(keys_label(&keymap, "reader"), "ctrl+g");
        assert_eq!(action_for(&keymap, Key::char('r')), None);
    }

    #[test]
    fn no_two_actions_share_a_key_in_a_preset() {
        for preset in [Preset::Vim, Preset::Plain] {
            let (keymap, _) = keymap(preset, &[]);
            let mut seen = std::collections::HashMap::new();
            for b in keymap.bindings().into_iter().filter(|b| !b.sequence) {
                for key in &b.keys {
                    if let Some(other) = seen.insert(*key, b.action.clone()) {
                        panic!("{key} is {other} and {} in {preset:?}", b.action);
                    }
                }
            }
        }
    }
}
