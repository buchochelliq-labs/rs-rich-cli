//! `rich_embed::end_all` ends the Browsh an engine started, with what it
//! started, and removes its configuration, while the engine is still held.
//! Against a stand-in for Browsh. A test file of its own, since `end_all`
//! ends every program of the process.

#![cfg(all(feature = "browsh", unix))]

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use rich_embed::{BrowshEngine, WebEngine};

fn running(pid: &str) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .map(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            let stat = stat.trim();
            !stat.is_empty() && !stat.starts_with('Z')
        })
        .unwrap_or(false)
}

#[test]
fn end_all_ends_a_held_browsh_and_its_configuration() {
    let dir =
        std::env::temp_dir().join(format!("rich-embed-end-all-browsh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("browsh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             out='{dir}'\n\
             printf '%s' \"$XDG_CONFIG_HOME\" > \"$out/home\"\n\
             sleep 60 &\n\
             printf '%s' $! > \"$out/child\"\n\
             touch \"$out/ready\"\n\
             wait\n",
            dir = dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut engine = BrowshEngine::new().program(script.display().to_string());
    engine.resize(80, 24).unwrap();
    engine.open("https://example.com").unwrap();
    let start = Instant::now();
    while !dir.join("ready").exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "Browsh did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (home, child) = (read("home"), read("child"));
    assert!(running(&child) && std::path::Path::new(&home).is_dir());

    rich_embed::end_all();
    let start = Instant::now();
    while running(&child) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let child_left = running(&child);
    let config_left = std::path::Path::new(&home).exists();
    drop(engine);
    let _ = std::fs::remove_dir_all(&dir);
    if child_left {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &child])
            .status();
    }
    assert!(!child_left, "Browsh's child outlived end_all");
    assert!(!config_left, "the configuration outlived end_all");
}
