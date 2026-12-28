//! The `noctiluca` binary run as a script runs it, with no terminal and no
//! session: what it leaves behind, and what it refuses.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A directory of the test's own.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("noctiluca-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tmp")).unwrap();
    dir
}

/// `noctiluca ARGS`, everything it keeps under `home`.
fn noctiluca(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_noctiluca"));
    command
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("TMPDIR", home.join("tmp"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn files_kept_by_an_earlier_version_become_the_owners_only() {
    let home = scratch("modes");
    let data = home.join("data/noctiluca");
    std::fs::create_dir_all(&data).unwrap();
    let files = ["history.tsv", "session.tsv", "bookmarks.toml"].map(|name| data.join(name));
    for file in &files {
        std::fs::write(file, "").unwrap();
        set_mode(file, 0o644);
    }
    set_mode(&data, 0o755);
    set_mode(&home.join("data"), 0o755);
    // Its browser does not start: the files are seen to all the same.
    let out = noctiluca(
        &home,
        &["--dump", "text", "--chrome", "/nonexistent", "about:blank"],
    )
    .output()
    .unwrap();
    assert!(!out.status.success());
    for file in &files {
        assert_eq!(mode(file), 0o600, "{}", file.display());
    }
    assert_eq!(mode(&data), 0o700);
    // The directory the user keeps data in is not Noctiluca's to change.
    assert_eq!(mode(&home.join("data")), 0o755);

    // Nor is one the user put in its place with a link.
    let elsewhere = home.join("elsewhere");
    std::fs::rename(&data, &elsewhere).unwrap();
    set_mode(&elsewhere, 0o755);
    std::os::unix::fs::symlink(&elsewhere, &data).unwrap();
    let args = ["--dump", "text", "--chrome", "/nonexistent", "about:blank"];
    noctiluca(&home, &args).output().unwrap();
    assert_eq!(mode(&elsewhere), 0o755);
    let _ = std::fs::remove_dir_all(&home);
}

/// The temporary profiles left in a run's `TMPDIR`.
fn profiles(home: &Path) -> usize {
    std::fs::read_dir(home.join("tmp"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("rich-embed-chrome-")
        })
        .count()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Send `signal` to `run`, and check that it ends by that signal with its
/// profile gone.
fn ends_by(mut run: Child, signal: (&str, i32), home: &Path) {
    let sent = Command::new("kill")
        .args([&format!("-{}", signal.0), &run.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    let mut status = None;
    wait_for("the signal did not end it", || {
        status = run.try_wait().unwrap();
        status.is_some()
    });
    assert_eq!(status.unwrap().signal(), Some(signal.1), "{}", signal.0);
    assert_eq!(profiles(home), 0, "{} left a profile", signal.0);
}

const SIGNALS: [(&str, i32); 3] = [("INT", 2), ("TERM", 15), ("HUP", 1)];

/// While the browser starts: a stand-in that never answers.
#[test]
fn a_dump_stopped_by_a_signal_ends_its_browser_and_removes_its_profile() {
    for signal in SIGNALS {
        let home = scratch(signal.0);
        let (chrome, pid) = (home.join("chrome"), home.join("pid"));
        std::fs::write(
            &chrome,
            format!("#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n", pid.display()),
        )
        .unwrap();
        set_mode(&chrome, 0o700);
        let chrome = chrome.to_str().unwrap();
        let args = ["--dump", "text", "--chrome", chrome, "about:blank"];
        let run = noctiluca(&home, &args).spawn().unwrap();
        let started = || std::fs::read_to_string(&pid).unwrap_or_default();
        wait_for("no browser", || started().ends_with('\n'));
        assert_eq!(profiles(&home), 1);
        ends_by(run, signal, &home);
        let gone = || {
            !Command::new("kill")
                .args(["-0", started().trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        wait_for("the browser stayed", gone);
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// With a real Chrome at work, when `RICH_EMBED_CHROME` names one.
#[test]
fn a_dump_of_a_real_page_stopped_by_a_signal_removes_its_profile() {
    let Some(chrome) = std::env::var_os("RICH_EMBED_CHROME") else {
        eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
        return;
    };
    for signal in SIGNALS {
        // A page that never answers, so the dump waits.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let home = scratch(&format!("live-{}", signal.0));
        let run = noctiluca(&home, &["--dump", "text", &url])
            .env("RICH_EMBED_CHROME", &chrome)
            .spawn()
            .unwrap();
        // Asked for: the browser runs, and its profile is in use.
        let _asked = server.accept().unwrap();
        assert_eq!(profiles(&home), 1);
        ends_by(run, signal, &home);
        let _ = std::fs::remove_dir_all(&home);
    }
}

#[test]
fn the_raster_view_refuses_what_it_does_not_do() {
    let home = scratch("raster");
    for switch in ["--no-js", "--control", "--read-only"] {
        let args = [
            "--raster",
            switch,
            "--chrome",
            "/nonexistent",
            "about:blank",
        ];
        let out = noctiluca(&home, &args).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(
            said.contains(&format!("{switch} does nothing in the raster view")),
            "{said}"
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}
