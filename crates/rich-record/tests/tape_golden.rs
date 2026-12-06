//! The tape language as a promise (#956 item 4): every tape in `docs/tapes/`
//! (the live ones in `docs/tapes/live/` too) and
//! `tests/fixtures/every-command.tape` parses to the steps recorded in
//! `tests/golden/tapes.txt`, in every release of 1.x. A change to how one of
//! them parses fails here. Run with `RICH_RECORD_BLESS=1` to rewrite the
//! file only for a change the language promises (a new command, say), never
//! to accept a difference.
#![cfg(feature = "record")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/tapes.txt");

/// The tapes, in name order: the docs' and the every-command fixture.
fn tapes() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let docs = root.join("../../docs/tapes");
    let mut tapes: Vec<PathBuf> = [docs.clone(), docs.join("live")]
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).expect("docs/tapes"))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "tape"))
        .collect();
    tapes.sort();
    tapes.push(root.join("tests/fixtures/every-command.tape"));
    tapes
}

/// A tape as it parsed: every setting, then every step with its line.
fn describe(path: &Path) -> String {
    let source = std::fs::read_to_string(path).unwrap();
    let tape =
        rich_record::tape::parse(&source).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut out = String::new();
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/tapes");
    let name = match path.strip_prefix(&docs) {
        Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
        Err(_) => path.file_name().unwrap().to_string_lossy().into_owned(),
    };
    let _ = writeln!(out, "== {name}");
    let _ = writeln!(out, "size {}x{}", tape.columns, tape.rows);
    let _ = writeln!(out, "title {:?}", tape.title);
    let _ = writeln!(out, "shell {:?}", tape.shell);
    let _ = writeln!(out, "env {:?}", tape.env);
    for mask in &tape.masks {
        let _ = writeln!(out, "mask {mask:?}");
    }
    let _ = writeln!(
        out,
        "look window={:?} caption={:?} keys={:?} font={:?}",
        tape.window_frame, tape.caption, tape.key_overlay, tape.font_size
    );
    let _ = writeln!(
        out,
        "outputs {:?}",
        tape.outputs.as_deref().unwrap_or_default()
    );
    let _ = writeln!(
        out,
        "video fps={:?} kitty={} repeat={:?} audio={}",
        tape.frame_rate, tape.kitty_keyboard, tape.key_repeat, tape.audio
    );
    for warning in &tape.warnings {
        let _ = writeln!(out, "warning {warning:?}");
    }
    for (line, step) in &tape.steps {
        let _ = writeln!(out, "{line}: {step:?}");
    }
    out
}

#[test]
fn every_docs_tape_parses_to_the_same_steps() {
    let tapes = tapes();
    assert!(tapes.len() > 80, "found {} tapes", tapes.len());
    let got: String = tapes.iter().map(|path| describe(path)).collect();
    if std::env::var_os("RICH_RECORD_BLESS").is_some() {
        std::fs::write(GOLDEN, &got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(GOLDEN).expect("tests/golden/tapes.txt");
    if got != want {
        let diff = rich_ext::diff::engine::TextDiff::new(&want, &got).unified("golden", "parsed");
        panic!("a tape parses differently from tests/golden/tapes.txt:\n{diff}");
    }
}

#[test]
fn the_every_command_fixture_uses_every_command() {
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/every-command.tape"),
    )
    .unwrap();
    for word in [
        "Set TapeVersion",
        "Set Size",
        "Set Title",
        "Set Caption",
        "Set WindowFrame",
        "Set KeyOverlay",
        "Set Shell",
        "Set Env",
        "Set Framerate",
        "Set FontSize",
        "Set KittyKeyboard",
        "Set KeyRepeat",
        "Set Audio",
        "Set TypingDelay",
        "Set Timeout",
        "Write",
        "Exec",
        "Type",
        "KeyDown",
        "KeyUp",
        "Hold",
        "Click",
        "RightClick",
        "MiddleClick",
        "DoubleClick",
        "Drag",
        "ScrollUp",
        "ScrollDown",
        "MouseMove",
        "Sleep",
        "Wait",
        "Screenshot",
        "Hide",
        "Show",
        "Resize",
        "Mask",
        "Output",
    ] {
        assert!(
            source.lines().any(|line| line.starts_with(word)),
            "{word} is missing from the fixture"
        );
    }
}
