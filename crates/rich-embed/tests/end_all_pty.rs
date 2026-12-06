//! `rich_embed::end_all` ends a `LocalPty`'s program, and what it started
//! in its process group, while the host is still held (an app's state that
//! lasts until the process exits). A test file of its own, since `end_all`
//! ends every program of the process.

#![cfg(unix)]

use std::time::{Duration, Instant};

use rich_embed::{LocalPty, PtyHost};

/// Whether process `pid` is still running (and not just waiting to be
/// reaped).
fn running(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            let stat = stat.trim();
            !stat.is_empty() && !stat.starts_with('Z')
        })
        .unwrap_or(false)
}

/// The two process ids the script prints: `pids:<shell> <child>`.
fn read_pids(pty: &mut LocalPty) -> (u32, u32) {
    let start = Instant::now();
    let mut out = String::new();
    while start.elapsed() < Duration::from_secs(10) {
        out.push_str(&String::from_utf8_lossy(&pty.read()));
        let mut ids = out
            .split("pids:")
            .nth(1)
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|id| id.parse().ok());
        if let (Some(shell), Some(child)) = (ids.next(), ids.next()) {
            return (shell, child);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no pids in {out:?}");
}

#[test]
fn end_all_ends_a_held_programs_whole_group() {
    // A shell that ignores hang-ups, and a child of its own in its group.
    let script = "trap '' HUP; sleep 60 & echo pids:$$ $! end; wait";
    let mut pty = LocalPty::new(["sh", "-c", script]);
    pty.start(40, 4).unwrap();
    let (shell, child) = read_pids(&mut pty);
    assert!(running(shell) && running(child));
    rich_embed::end_all();
    let start = Instant::now();
    while (running(shell) || running(child)) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!running(shell), "the program outlived end_all");
    assert!(!running(child), "its child outlived end_all");
    // The host still answers, and reports the end.
    let start = Instant::now();
    while pty.exit_status().is_none() && start.elapsed() < Duration::from_secs(5) {
        pty.read();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(pty.exit_status().is_some_and(|status| !status.success()));
    // Nothing is left to end: a second call, and a kill, are harmless.
    rich_embed::end_all();
    pty.kill().unwrap();
}
