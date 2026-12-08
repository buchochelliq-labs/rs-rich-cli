//! The in-process entry points (`rich_cli::__private`), as the Python wheel
//! uses them (#963 items 1 and 10): inside a host no command installs a
//! Ctrl+C handler or ends the process; every error is an exit status.

use std::ffi::OsString;
use std::process::ExitCode;

fn embedded(args: &[&str]) -> ExitCode {
    let mut all: Vec<OsString> = vec!["--no-config".into()];
    all.extend(args.iter().map(Into::into));
    rich_cli::__private::run_embedded(Vec::new(), all)
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("rich-embedding-{name}"))
        .tempdir()
        .unwrap()
}

#[test]
fn a_bench_comparison_that_cannot_read_returns_its_status() {
    let dir = scratch("bench");
    let missing = dir.path().join("missing.json");
    let missing = missing.to_str().unwrap();
    // `process::exit` here would end this test binary.
    assert_eq!(
        embedded(&["bench", "compare", missing, missing]),
        ExitCode::from(3)
    );
}

#[test]
fn man_pages_that_cannot_be_written_return_their_status() {
    let dir = scratch("man");
    let file = dir.path().join("a-file");
    std::fs::write(&file, "not a directory").unwrap();
    let target = file.join("man");
    assert_eq!(
        embedded(&["docs", "man", "--output", target.to_str().unwrap()]),
        ExitCode::from(3)
    );
}

/// A handler can be installed once per process: a second `--batch` run in
/// one host failed to install its own. Inside a host none is installed.
#[test]
fn batch_runs_again_in_the_same_host() {
    let dir = scratch("batch");
    let input = dir.path().join("a.md");
    std::fs::write(&input, "# hi\n").unwrap();
    let input = input.to_str().unwrap();
    for _ in 0..2 {
        assert_eq!(
            embedded(&["--batch", "--dry-run", input]),
            ExitCode::SUCCESS
        );
    }
}
