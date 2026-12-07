//! File names that are not UTF-8 (#958 item 13): an entry keeps its name on
//! the disk beside the name it shows, and every action takes the real one,
//! so two names that show the same never act on each other's file.
//!
//! Not on macOS: its file systems refuse a name that is not UTF-8
//! (`EILSEQ`), so the case cannot arise there.

#![cfg(all(unix, not(target_os = "macos"), feature = "files"))]

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use intuituive::files::listing::{Sort, read_dir};
use intuituive::files::{miller, selection};
use intuituive::prelude::*;

/// A directory with `a\xff` (not UTF-8) and `a\u{FFFD}` (what the first
/// shows as), each holding its own text.
fn twins(name: &str) -> (PathBuf, OsString, OsString) {
    let root = std::env::temp_dir().join(format!("iu-names-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let raw = OsString::from_vec(b"a\xff".to_vec());
    let shown = OsString::from("a\u{FFFD}");
    std::fs::write(root.join(&raw), "raw").unwrap();
    std::fs::write(root.join(&shown), "shown").unwrap();
    (root, raw, shown)
}

#[test]
fn a_listing_keeps_each_name_on_the_disk() {
    let (root, raw, shown) = twins("listing");
    let entries = read_dir(&root, false, Sort::default()).unwrap();
    assert_eq!(entries.len(), 2);
    // Both show the same; each keeps its own name and path.
    assert!(entries.iter().all(|e| e.name == "a\u{FFFD}"));
    let mut names: Vec<OsString> = entries.iter().map(|e| e.file_name.clone()).collect();
    names.sort();
    let mut expected = vec![raw, shown];
    expected.sort();
    assert_eq!(names, expected);
    let texts: Vec<String> = entries
        .iter()
        .map(|e| std::fs::read_to_string(e.path_in(&root)).unwrap())
        .collect();
    assert!(texts.contains(&"raw".to_string()) && texts.contains(&"shown".to_string()));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn miller_acts_on_the_hovered_entrys_own_file() {
    let (root, raw, shown) = twins("miller");
    let start = root.clone();
    let paths = std::rc::Rc::new(std::cell::RefCell::new(Vec::<PathBuf>::new()));
    let seen = paths.clone();
    let app = App::new(move || {
        let seen = seen.clone();
        let m = miller(start.clone());
        let picked = selection(m);
        m.navigation(m.view())
            .on_key("space", move |_| {
                if let Some(path) = m.hovered_path() {
                    picked.toggle(path);
                }
            })
            .on_key("p", move |_| *seen.borrow_mut() = m.targets())
    })
    .wait_for_tasks(true);
    let mut driver = app.driver(60, 4);
    // Select both, one under the cursor at a time, then ask for the
    // targets: two paths, one per file on the disk.
    driver.press("space j space p");
    driver.settle();
    let mut targets = paths.borrow().clone();
    targets.sort();
    let mut expected = vec![root.join(&raw), root.join(&shown)];
    expected.sort();
    assert_eq!(targets, expected);
    std::fs::remove_dir_all(&root).ok();
}
