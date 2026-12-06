//! Keymap ids and default keys as a promise (the `keymap` docs): every
//! built-in binding's `context.action` and its default keys, against a
//! golden list. An id leaves only in a major and a default key is only
//! ever added to in a minor, so a change here is reviewed against that
//! rule. `RICH_BLESS=1` rewrites the list.

use std::collections::BTreeMap;
use std::path::Path;

use rich_interact::edit_keys::{editor_keymap, emacs_keymap};
use rich_interact::keymap::Keymap;
use rich_interact::overlay::{Help, Shortcuts, overlays_keymap, palette_keymap};
use rich_interact::viewport::viewport_keymap;
use rich_interact::{
    ColorPicker, Component, Confirm, FilePicker, Form, Input, TextArea, approve_keymap,
    date_keymap, input_keymap, jump_keymap, log_filter_keymap, log_view_keymap, pager_keymap,
    pager_search_keymap, paginator_keymap, reorder_keymap, select_keymap, table_keymap,
    tree_keymap,
};

fn ids() -> BTreeMap<String, String> {
    let mut keymaps: Vec<Keymap> = vec![
        approve_keymap(),
        date_keymap(),
        editor_keymap(),
        emacs_keymap(),
        input_keymap(),
        jump_keymap(),
        log_filter_keymap(),
        log_view_keymap(),
        overlays_keymap(),
        pager_keymap(),
        pager_search_keymap(),
        paginator_keymap(),
        palette_keymap(),
        reorder_keymap(),
        select_keymap(),
        table_keymap(),
        tree_keymap(),
        viewport_keymap(),
        Confirm::new("Sure?").keymap(),
        ColorPicker::new("Colour").keymap(),
        TextArea::new("Text").keymap(),
        FilePicker::new("File", ".").keymap(),
        Form::new("Form")
            .input("name", Input::new("Name"))
            .choice("pick", "Pick", ["a", "b"])
            .toggle("on", "On", true)
            .keymap(),
    ];
    keymaps.push(Help::new(&Keymap::default()).keymap());
    keymaps.push(Shortcuts::new(&Keymap::default()).keymap());
    let mut ids = BTreeMap::new();
    for keymap in keymaps {
        for binding in keymap.bindings() {
            let keys: Vec<String> = binding.keys.iter().map(ToString::to_string).collect();
            ids.insert(binding.id(), keys.join(" "));
        }
    }
    ids
}

#[test]
fn keymap_ids_and_default_keys_match_the_golden_list() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/keymap_ids.txt");
    let mut table =
        String::from("# context.action = default keys (a 1.x promise; see the keymap docs)\n");
    for (id, keys) in ids() {
        table.push_str(&format!("{id} = {keys}\n"));
    }
    if std::env::var_os("RICH_BLESS").is_some() {
        std::fs::write(&path, &table).unwrap();
    }
    let golden = std::fs::read_to_string(&path).expect("tests/golden/keymap_ids.txt");
    // Every id in the list is still there with at least its keys: an id
    // never leaves and a default key is never taken away.
    let now = ids();
    for line in golden.lines().filter(|line| !line.starts_with('#')) {
        let (id, keys) = line.split_once(" = ").unwrap_or((line, ""));
        let current = now
            .get(id)
            .unwrap_or_else(|| panic!("keymap id {id} is gone: a major change"));
        for key in keys.split_whitespace() {
            assert!(
                current.split_whitespace().any(|k| k == key),
                "{id} lost its default key {key}: a major change"
            );
        }
    }
    assert!(
        golden == table,
        "keymap ids or default keys were added; rerun with RICH_BLESS=1 to record them"
    );
}
