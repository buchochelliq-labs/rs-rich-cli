//! A timedemo: replay input against an app with no waits and report what
//! each frame cost, as Doom's `-timedemo` does.
//!
//!     cargo run --release -p rs-rich-intuituive --example timedemo
//!     cargo run --release -p rs-rich-intuituive --example timedemo -- my.tape
//!
//! It replays the ops dashboard (the `dashboard` example) with a scripted
//! run of selections, log lines and a minute of its timer, or the input of
//! a rich-record tape given as the argument, at the tape's size. Set
//! `RICH_PAINT_STRATEGY` to compare paint strategies.
//!
//! rs-rich-record reads the tape (`rich_record::tape::parse`, the tape
//! language's one reader); [`tape_script`] keeps its input: keys, typing,
//! sleeps and resizes, without the shell or the program it would start.

#[path = "dashboard.rs"]
#[allow(dead_code)]
mod dashboard;

use std::time::Duration;

use intuituive::interact::headless::Script;
use intuituive::interact::{Event, Key};
use rich_record::Tape;
use rich_record::keyboard::Press;
use rich_record::tape::{Key as TapeKey, Modifiable, Step};

fn main() {
    let (script, (width, height)) = match std::env::args().nth(1) {
        Some(path) => {
            let tape = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                eprintln!("{path}: {e}");
                std::process::exit(2)
            });
            let tape = rich_record::tape::parse(&tape).unwrap_or_else(|e| {
                eprintln!("{path}: {e}");
                std::process::exit(2)
            });
            tape_script(&tape)
        }
        None => {
            let mut script = Script::new();
            for _ in 0..50 {
                script = script.keys("down down l");
            }
            (
                script.wait(Duration::from_secs(60)).keys("up up up"),
                (100, 30),
            )
        }
    };
    let demo = dashboard::dashboard(true).timedemo(script, width, height);
    println!("{demo}");
}

/// A tape's input as a [`Script`], with the size it asks for: `Type` (a
/// key a character, `Set TypingDelay` apart), key steps with their counts,
/// `KeyDown`, `KeyUp` and `Hold`, `Sleep` and `Resize`. Steps about the
/// shell, the recording or its output are left out: a timedemo replays
/// input only.
pub fn tape_script(tape: &Tape) -> (Script, (u16, u16)) {
    let mut script = Script::new();
    let mut typing = Duration::from_millis(40);
    for (_, step) in &tape.steps {
        match step {
            Step::TypingDelay(delay) => typing = *delay,
            Step::Type(text) => {
                for (i, c) in text.chars().enumerate() {
                    if i > 0 && !typing.is_zero() {
                        script = script.wait(typing);
                    }
                    script = script.event(Event::Key(Key::char(c)));
                }
            }
            Step::Key { key, count } => {
                if let Some(key) = key_of(*key) {
                    for _ in 0..*count {
                        script = script.event(Event::Key(key));
                    }
                }
            }
            Step::Sleep(wait) => script = script.wait(*wait),
            Step::Resize { columns, rows } => script = script.resize(*columns, *rows),
            Step::KeyDown(press) | Step::KeyUp(press) | Step::Hold { key: press, .. } => {
                let Some(key) = press_of(*press) else {
                    continue;
                };
                if !matches!(step, Step::KeyUp(_)) {
                    script = script.event(Event::Key(key));
                }
                if let Step::Hold { duration, .. } = step {
                    script = script.wait(*duration);
                }
                if !matches!(step, Step::KeyDown(_)) {
                    script = script.event(Event::KeyUp(key));
                }
            }
            _ => {}
        }
    }
    (script, (tape.columns, tape.rows))
}

/// A held key or character as rs-rich-interact's key.
fn press_of(press: Press) -> Option<Key> {
    match press {
        Press::Char(c) => Some(Key::char(c)),
        Press::Key(key) => key_of(key),
    }
}

/// A tape's key as rs-rich-interact's, by its name (`ctrl+shift+left`).
fn key_of(key: TapeKey) -> Option<Key> {
    let name = match key {
        TapeKey::Enter => "enter".to_string(),
        TapeKey::Tab => "tab".into(),
        TapeKey::Space => "space".into(),
        TapeKey::Backspace => "backspace".into(),
        TapeKey::Escape => "escape".into(),
        TapeKey::ShiftTab => "shift+tab".into(),
        TapeKey::Ctrl(c) => format!("ctrl+{}", c.to_ascii_lowercase()),
        TapeKey::Alt(c) => return Key::parse(&format!("alt+{c}")),
        TapeKey::Modified { key, mods } => {
            let mut name = String::new();
            for (bit, modifier) in [(4, "ctrl+"), (2, "alt+"), (1, "shift+")] {
                if mods.saturating_sub(1) & bit != 0 {
                    name.push_str(modifier);
                }
            }
            name + &modifiable(key)?
        }
        other => modifiable(match other {
            TapeKey::Up => Modifiable::Up,
            TapeKey::Down => Modifiable::Down,
            TapeKey::Left => Modifiable::Left,
            TapeKey::Right => Modifiable::Right,
            TapeKey::Home => Modifiable::Home,
            TapeKey::End => Modifiable::End,
            TapeKey::PageUp => Modifiable::PageUp,
            TapeKey::PageDown => Modifiable::PageDown,
            TapeKey::Delete => Modifiable::Delete,
            TapeKey::Insert => Modifiable::Insert,
            TapeKey::F(n) => Modifiable::F(n),
            _ => return None,
        })?,
    };
    Key::parse(&name)
}

/// The name of a key that takes modifiers.
fn modifiable(key: Modifiable) -> Option<String> {
    Some(match key {
        Modifiable::Up => "up".into(),
        Modifiable::Down => "down".into(),
        Modifiable::Left => "left".into(),
        Modifiable::Right => "right".into(),
        Modifiable::Home => "home".into(),
        Modifiable::End => "end".into(),
        Modifiable::PageUp => "pageup".into(),
        Modifiable::PageDown => "pagedown".into(),
        Modifiable::Delete => "delete".into(),
        Modifiable::Insert => "insert".into(),
        Modifiable::F(n) => format!("f{n}"),
        _ => return None,
    })
}
