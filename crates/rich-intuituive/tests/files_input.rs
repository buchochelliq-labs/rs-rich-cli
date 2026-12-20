//! The `files` components and the files they are shown: what they run,
//! what they open, how much they read, and what they draw from a name.
#![cfg(feature = "files")]

#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(unix)]
use std::time::{Duration, Instant};

use intuituive::Driver;
use intuituive::files::listing::{MAX_DIR_ENTRIES, Sort, read_dir_up_to};
use intuituive::files::*;
use intuituive::prelude::*;

fn tree(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("intuituive-input-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn rows(driver: &Driver) -> Vec<String> {
    driver
        .screen()
        .plain()
        .iter()
        .map(|r| r.trim_end().to_string())
        .collect()
}

/// A preview of `path` as the components load it.
#[cfg(unix)]
fn preview_of(path: &Path) -> Preview {
    load_preview(path, &PreviewSettings::default(), &[])
}

/// A FIFO with no writer, a socket and a character device are described,
/// never opened: the preview returns at once.
#[cfg(unix)]
#[test]
fn special_files_are_described_not_opened() {
    let root = tree("special");
    let fifo = root.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    if made.is_ok_and(|s| s.success()) {
        let start = Instant::now();
        let shown = preview_of(&fifo);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(shown, Preview::Note("[warning]a named pipe (FIFO)".into()));
        // A link to it is the same.
        let link = root.join("to-pipe");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        assert_eq!(
            preview_of(&link),
            Preview::Note("[warning]a named pipe (FIFO)".into())
        );
    }
    let socket = root.join("sock");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    assert_eq!(
        preview_of(&socket),
        Preview::Note("[warning]a socket".into())
    );
    let zero = Path::new("/dev/zero");
    if zero.exists() {
        assert_eq!(
            preview_of(zero),
            Preview::Note("[warning]a character device".into())
        );
    }
    // A previewer is not asked about one either.
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = asked.clone();
    let previewer = Previewer::new(move |_, _, _| {
        seen.store(true, std::sync::atomic::Ordering::SeqCst);
        None
    });
    load_preview(&socket, &PreviewSettings::default(), &[previewer]);
    assert!(!asked.load(std::sync::atomic::Ordering::SeqCst));
    std::fs::remove_dir_all(&root).ok();
}

/// No component runs git unless the app asks for a status with
/// `git_status`: a `git` that leaves a mark shows it.
#[cfg(unix)]
#[test]
fn the_components_run_git_only_when_asked() {
    use std::os::unix::fs::PermissionsExt;
    let root = tree("git");
    let bin = root.join("bin");
    let shown = root.join("shown");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&shown).unwrap();
    std::fs::write(shown.join("notes.md"), "x").unwrap();
    let mark = root.join("git-ran");
    let git = bin.join("git");
    std::fs::write(
        &git,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", mark.display()),
    )
    .unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // SAFETY: the only test in this file that reads PATH, and nothing else
    // runs a program while it is set.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("PATH", &path);
    }
    let run = |with_git: bool| {
        let dir = shown.clone();
        let app = App::new(move || {
            let columns = miller(dir.clone());
            let model = dir_model(move || Some(columns.cwd.get()));
            let mut options = FileListOptions::new();
            if with_git {
                options = options.git(git_status(model));
            }
            row([columns.view(), file_list(model, signal(0), options)])
        })
        .wait_for_tasks(true);
        let mut driver = app.driver(60, 4);
        for _ in 0..10 {
            driver.settle();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    run(false);
    assert!(!mark.exists(), "a component ran git unasked");
    run(true);
    assert!(mark.exists(), "git_status runs git");
    std::fs::remove_dir_all(&root).ok();
}

/// A name with bidirectional controls or zero-width characters shows them
/// as stand-ins: `invoice\u{202E}fdp.exe` cannot pass for `invoiceexe.pdf`.
#[test]
fn format_characters_in_a_name_are_shown_not_obeyed() {
    let root = tree("cf");
    for name in ["invoice\u{202E}fdp.exe", "a\u{200B}b.txt", "plain.txt"] {
        if std::fs::write(root.join(name), "").is_err() {
            // A file system that refuses such names: nothing to show.
            return;
        }
    }
    let dir = root.clone();
    let app = App::new(move || {
        let dir = dir.clone();
        let model = dir_model(move || Some(dir.clone()));
        file_list(model, signal(0), FileListOptions::new())
    });
    let mut driver = app.driver(40, 4);
    driver.settle();
    let screen = rows(&driver).join("\n");
    assert!(
        !screen.contains('\u{202E}') && !screen.contains('\u{200B}'),
        "{screen:?}"
    );
    assert!(screen.contains("invoice\u{FFFD}fdp.exe"), "{screen:?}");
    assert!(screen.contains("a\u{FFFD}b.txt"), "{screen:?}");
    assert!(screen.contains("plain.txt"), "{screen:?}");
    std::fs::remove_dir_all(&root).ok();
}

/// A directory listing reads at most its limit, and counts the rest.
#[test]
fn a_listing_reads_up_to_its_limit_and_counts_the_rest() {
    let root = tree("limit");
    for i in 0..25 {
        std::fs::write(root.join(format!("f{i:02}")), "").unwrap();
    }
    let listed = read_dir_up_to(&root, false, Sort::default(), 10).unwrap();
    assert_eq!((listed.entries.len(), listed.more), (10, 15));
    let all = read_dir_up_to(&root, false, Sort::default(), MAX_DIR_ENTRIES).unwrap();
    assert_eq!((all.entries.len(), all.more), (25, 0));
    let dir = root.clone();
    let app = App::new(move || {
        let dir = dir.clone();
        let model = dir_model(move || Some(dir.clone()));
        model.limit.set(20);
        text(move || format!("{} shown, {} more", model.len(), model.more()))
    });
    assert_eq!(
        app.render_with(&[], 30, 1).unwrap()[0].trim_end(),
        "20 shown, 5 more"
    );
    std::fs::remove_dir_all(&root).ok();
}

/// An external previewer gets a relative path that starts with `-` as a
/// path (`./-x`), never as an option; its output is capped; its files go in
/// a private directory of the process's own.
#[cfg(unix)]
#[test]
fn external_previewers_get_paths_and_bounded_output() {
    let root = tree("previewer");
    std::fs::write(root.join("-n"), "hello\n").unwrap();
    // `cat -n` would number the lines; `cat ./-n` prints the file.
    let previewer = Previewer::command("*", &["cat", "%s"]);
    let here = std::env::current_dir().unwrap();
    std::env::set_current_dir(&root).unwrap();
    let shown = previewer.preview(Path::new("-n"), "text/plain", &PreviewSettings::default());
    std::env::set_current_dir(here).unwrap();
    let Some(Preview::Code(lines)) = shown else {
        panic!("{shown:?}")
    };
    assert_eq!(lines[0][0].text, "hello");
    // A previewer that never stops writing is stopped at the cap.
    let endless = Previewer::command("*", &["yes", "%w"]);
    let start = Instant::now();
    let shown = endless.preview(&root.join("-n"), "text/plain", &PreviewSettings::default());
    assert!(start.elapsed() < Duration::from_secs(30));
    assert!(matches!(shown, Some(Preview::Code(_))), "{shown:?}");
    // An image written by a previewer is kept in a directory only this
    // user can read, made by this process.
    let ppm = Previewer::command(
        "*",
        &[
            "sh",
            "-c",
            "printf 'P3\\n1 1\\n255\\n255 0 0\\n' > \"$1\"",
            "sh",
            "%o",
        ],
    );
    let shown = ppm.preview(&root.join("-n"), "text/plain", &PreviewSettings::default());
    let Some(Preview::Image { path: image, .. }) = shown else {
        panic!("{shown:?}")
    };
    let dir = image.parent().unwrap();
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::symlink_metadata(dir).unwrap();
    assert!(meta.is_dir() && !meta.file_type().is_symlink());
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with(&format!("intuituive-{}-", std::process::id())),
        "{name}"
    );
    std::fs::remove_dir_all(&root).ok();
}
