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
