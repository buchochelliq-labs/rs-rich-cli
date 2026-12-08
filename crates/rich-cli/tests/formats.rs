//! The files rs-rich-cli promises for 1.x (`docs/formats/rich-config.md`,
//! `docs/formats/rich-marketplace-state.md`): a `config.toml` that 0.1
//! reads, every key in it, loads in every 1.x with no warning. A key may be
//! added in a minor; none is removed: update the document, the golden file
//! and this test together.

use std::path::{Path, PathBuf};
use std::process::Command;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/formats/config-1.toml")
}

fn rich(args: &[&str], dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(args)
        .current_dir(dir)
        .env_remove("NO_COLOR")
        .env("HOME", dir)
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap()
}

#[test]
fn the_golden_config_validates_with_no_warning() {
    let dir = tempfile::Builder::new()
        .prefix("rich-formats-golden")
        .tempdir()
        .unwrap();
    let config = golden();
    let output = rich(
        &["config", "validate", "--config", config.to_str().unwrap()],
        dir.path(),
    );
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["valid"], true);
    assert_eq!(report["warnings"], serde_json::json!([]), "{report}");
    // Its profiles select too.
    for profile in ["ci", "tables"] {
        let output = rich(
            &[
                "config",
                "validate",
                "--config",
                config.to_str().unwrap(),
                "--profile",
                profile,
            ],
            dir.path(),
        );
        assert!(output.status.success(), "{profile}: {output:?}");
    }
}

#[test]
fn the_golden_config_holds_every_key() {
    let dir = tempfile::Builder::new()
        .prefix("rich-formats-keys")
        .tempdir()
        .unwrap();
    let output = rich(&["docs", "config"], dir.path());
    assert!(output.status.success(), "{output:?}");
    let reference = String::from_utf8(output.stdout).unwrap();
    let golden = std::fs::read_to_string(golden()).unwrap();
    let mut keys = 0;
    for line in reference.lines() {
        let Some(rest) = line.strip_prefix("| `") else {
            continue;
        };
        let Some((key, _)) = rest.split_once('`') else {
            continue;
        };
        keys += 1;
        let set = golden.lines().any(|line| {
            line.starts_with(&format!("{key} =")) || line.contains(&format!(".{key}]]"))
        });
        assert!(set, "config-1.toml does not set {key}");
    }
    assert!(keys > 40, "the reference listed {keys} keys:\n{reference}");
}

#[test]
fn a_later_files_keys_warn_once_and_still_load() {
    let dir = tempfile::Builder::new()
        .prefix("rich-formats-later")
        .tempdir()
        .unwrap();
    std::fs::write(
        dir.path().join("rich.toml"),
        "version = 1\n[defaults]\nwidth = 30\nfrom_a_later_rich = true\n[later_table]\nx = 1\n",
    )
    .unwrap();
    let output = rich(&["--print", "hello"], dir.path());
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.matches("rich: warning:").count(), 1, "{stderr}");
    assert!(stderr.contains("from_a_later_rich"), "{stderr}");
    assert!(stderr.contains("later_table"), "{stderr}");
    let output = rich(&["config", "validate"], dir.path());
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    // A newer schema is refused in the user's own file, by name.
    std::fs::create_dir_all(dir.path().join(".config/rich")).unwrap();
    std::fs::write(dir.path().join(".config/rich/config.toml"), "version = 2\n").unwrap();
    let output = rich(&["--print", "hello"], dir.path());
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("needs a newer rich"),
        "{output:?}"
    );
}

/// The fuzz target's properties (`fuzz/fuzz_targets/cli_files.rs`) on its
/// seeds: a state file reads to what it writes, and shown text carries no
/// hidden character.
#[test]
fn the_fuzz_targets_properties_hold_on_their_seeds() {
    use rich_cli::__private::testing::{parse_config, state_round_trip, visible};
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/cli_files");
    let config = std::fs::read(seeds.join("config")).unwrap();
    let warnings = parse_config(&String::from_utf8_lossy(&config[1..])).unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let state = std::fs::read(seeds.join("state")).unwrap();
    let written = state_round_trip(&state[1..]).unwrap();
    assert!(written.contains("\"later\""), "{written}");
    assert_eq!(
        state_round_trip(written.as_bytes()).as_deref(),
        Some(written.as_str())
    );
    let text = std::fs::read(seeds.join("text")).unwrap();
    let shown = visible(&String::from_utf8_lossy(&text[1..]));
    assert!(
        !shown.contains('\u{202e}') && !shown.contains('\u{1b}'),
        "{shown:?}"
    );
    assert!(shown.contains("👩\u{200d}💻"), "{shown:?}");
    // The shared tokenizer (#964): idempotent, and `--` ends it.
    use rich_cli::__private::testing::{report_json, tokenize};
    let args = std::fs::read(seeds.join("args")).unwrap();
    let args: Vec<String> = String::from_utf8_lossy(&args[1..])
        .split('\n')
        .map(str::to_string)
        .collect();
    let once = tokenize(args).unwrap();
    assert_eq!(tokenize(once.clone()), Ok(once.clone()));
    assert_eq!(
        once,
        [
            "--report",
            "json",
            "spin",
            "--title",
            "Build ☕",
            "make",
            "--jobs=4",
            "--",
            "--width=3"
        ]
    );
    // The envelope's JSON: no DEL or C1 character, and the same value.
    let report = std::fs::read(seeds.join("report")).unwrap();
    let text = String::from_utf8_lossy(&report[1..]).into_owned();
    let written = report_json(&serde_json::Value::String(text.clone()));
    assert!(
        !written
            .chars()
            .any(|c| c == '\u{7f}' || ('\u{80}'..='\u{9f}').contains(&c)),
        "{written:?}"
    );
    let back: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(back, serde_json::Value::String(text));
}
