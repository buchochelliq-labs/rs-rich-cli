//! The key-name grammar as a promise (the `event` module's "Key names"):
//! every key and modifier combination, its canonical name, and what that
//! name parses back to, against a golden table. A change to a written name
//! fails here. `RICH_BLESS=1` rewrites the table.

use std::fmt::Write as _;
use std::path::Path;

use rich_interact::event::punctuation;
use rich_interact::{Key, KeyCode, ModifierKey, Modifiers};

fn codes() -> Vec<KeyCode> {
    let mut codes = vec![
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Escape,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Menu,
        KeyCode::Modifier(ModifierKey::Shift),
        KeyCode::Modifier(ModifierKey::Ctrl),
        KeyCode::Modifier(ModifierKey::Alt),
        KeyCode::Modifier(ModifierKey::Super),
    ];
    codes.extend((1..=35).map(KeyCode::F));
    codes.extend(['a', 'z', 'A', 'Z', '0', '9', ' ', 'é'].map(KeyCode::Char));
    // Every punctuation key, by its character.
    let mut marks: Vec<char> = "=-+_/\\.,;:'\"`~[]{}()<>?!@#$%^&*|".chars().collect();
    marks.dedup();
    codes.extend(marks.into_iter().map(KeyCode::Char));
    codes
}

fn modifiers() -> Vec<Modifiers> {
    (0..16u8)
        .map(|bits| {
            Modifiers::NONE
                .ctrl(bits & 1 != 0)
                .alt(bits & 2 != 0)
                .shift(bits & 4 != 0)
                .super_key(bits & 8 != 0)
        })
        .collect()
}

fn table() -> String {
    let mut out = String::from("# key (Debug) | Display | parse(Display) | round trip\n");
    for code in codes() {
        for held in modifiers() {
            let key = Key::with(code, held);
            let name = key.to_string();
            let back = Key::parse(&name);
            let shown = back.map_or("-".to_string(), |k| k.to_string());
            let same = if back == Some(key) { "=" } else { "≠" };
            writeln!(
                out,
                "{code:?} {}{}{}{} | {name} | {shown} | {same}",
                if held.ctrl { 'C' } else { '.' },
                if held.alt { 'A' } else { '.' },
                if held.shift { 'S' } else { '.' },
                if held.super_key { 'W' } else { '.' },
            )
            .unwrap();
        }
    }
    out
}

#[test]
fn every_key_name_matches_the_golden_table() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/key_names.txt");
    let table = table();
    if std::env::var_os("RICH_BLESS").is_some() {
        std::fs::write(&path, &table).unwrap();
    }
    let golden = std::fs::read_to_string(&path).expect("tests/golden/key_names.txt");
    assert!(
        golden == table,
        "key names changed; rerun with RICH_BLESS=1 if meant"
    );
}

/// `Display` is canonical: whatever it writes parses, and parsing it
/// again gives the same key, for every key a terminal can report that is
/// not Shift with a non-letter (which depends on the layout) or Shift with
/// a lower-case letter (it arrives as the capital).
#[test]
fn display_round_trips_for_canonical_keys() {
    for code in codes() {
        for held in modifiers() {
            let key = Key::with(code, held);
            let layout_bound = held.shift
                && match code {
                    KeyCode::Char(c) => !c.is_uppercase(),
                    _ => false,
                };
            let capital_with_shift =
                held.shift && matches!(code, KeyCode::Char(c) if c.is_uppercase());
            let backtab_shift = held.shift && matches!(code, KeyCode::BackTab | KeyCode::Tab);
            if layout_bound || capital_with_shift || backtab_shift {
                continue;
            }
            let name = key.to_string();
            assert_eq!(Key::parse(&name), Some(key), "{name}");
            assert_eq!(Key::parse(&name).unwrap().to_string(), name);
        }
    }
}

/// The accepted aliases keep their meaning.
#[test]
fn aliases_keep_their_meaning() {
    for (alias, canonical) in [
        ("return", "enter"),
        ("del", "delete"),
        ("esc", "escape"),
        ("control+x", "ctrl+x"),
        ("meta+x", "alt+x"),
        ("cmd+x", "super+x"),
        ("win+x", "super+x"),
        ("CTRL+X", "ctrl+x"),
        ("ctrl+A", "ctrl+a"),
        ("shift+a", "A"),
        ("backtab", "shift+tab"),
        ("ctrl++", "ctrl++"),
        ("comma", ","),
        ("F35", "f35"),
    ] {
        assert_eq!(
            Key::parse(alias).map(|k| k.to_string()).as_deref(),
            Some(canonical),
            "{alias}"
        );
    }
    for name in ["shift+1", "f0", "f36", "hyper+x", "ctrl+", ""] {
        assert_eq!(Key::parse(name), None, "{name}");
    }
    assert_eq!(punctuation("equals"), Some('='));
}
