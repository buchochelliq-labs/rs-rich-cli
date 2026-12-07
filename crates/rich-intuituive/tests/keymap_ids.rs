//! Every built-in keymap and action id, pinned (#958 item 9): an id leaves
//! only in a major, and a default key is only added to in a minor. A new id
//! is added to `tests/golden/keymap_ids.txt` in the minor that adds it.
//!
//! The ids: the widgets' bindings (`diff.next`, …, read from the sources,
//! so one added there is caught here), the editing actions a
//! `text_area.<action>` id remaps (rs-rich-interact's editor keymaps), the
//! system commands the palette lists (`app.theme`, …) and the app's own
//! actions `Ctx::run_action` takes (`app.quit`, …).

use std::collections::BTreeSet;
use std::path::Path;

/// The ids a source file binds with `binding_id`, `bind_id` or
/// `sequence_id` and a string literal.
fn bound_in(source: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for call in [".binding_id(\"", ".bind_id(\"", ".sequence_id(\""] {
        let mut rest = source;
        while let Some(at) = rest.find(call) {
            rest = &rest[at + call.len()..];
            if let Some(end) = rest.find('"') {
                ids.push(rest[..end].to_string());
            }
        }
    }
    ids
}

fn every_id() -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![src];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                // Doc examples bind ids of their own: only code lines.
                let code: String = source
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join("\n");
                ids.extend(bound_in(&code));
            }
        }
    }
    for keymap in [
        intuituive::interact::edit_keys::editor_keymap(),
        intuituive::interact::edit_keys::emacs_keymap(),
    ] {
        for binding in keymap.declared() {
            ids.insert(binding.id());
        }
    }
    for name in intuituive::SystemCommands::NAMES {
        ids.insert(format!("app.{name}"));
    }
    for action in ["quit", "bell", "help", "palette", "command_palette"] {
        ids.insert(format!("app.{action}"));
    }
    ids
}

#[test]
fn every_built_in_id_is_pinned() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/keymap_ids.txt");
    let found: Vec<String> = every_id().into_iter().collect();
    let text = found.join("\n") + "\n";
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&golden, &text).unwrap();
    }
    let pinned = std::fs::read_to_string(&golden).unwrap_or_default();
    let pinned: BTreeSet<&str> = pinned.lines().filter(|l| !l.is_empty()).collect();
    let now: BTreeSet<&str> = found.iter().map(String::as_str).collect();
    let gone: Vec<_> = pinned.difference(&now).collect();
    assert!(gone.is_empty(), "ids removed (a major only): {gone:?}");
    let new: Vec<_> = now.difference(&pinned).collect();
    assert!(
        new.is_empty(),
        "ids added: list them in tests/golden/keymap_ids.txt: {new:?}"
    );
}
