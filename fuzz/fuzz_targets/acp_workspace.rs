//! rs-rich-acp's `Workspace::check` on arbitrary paths under a scratch root
//! holding a file, a directory, a link out of the root and a dangling
//! link. A path it accepts always lies under the root; `controls_execution`
//! takes anything.
#![no_main]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use rich_acp::{Workspace, controls_execution};
use rich_fuzz::{MAX_PARSE_INPUT, text};

fn workspace() -> &'static Workspace {
    static WORKSPACE: OnceLock<Workspace> = OnceLock::new();
    WORKSPACE.get_or_init(|| {
        let base: PathBuf =
            std::env::temp_dir().join(format!("rich-fuzz-acp-{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::create_dir_all(base.join("outside")).unwrap();
        std::fs::write(root.join("file.txt"), "x").unwrap();
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(base.join("outside"), root.join("out"));
            let _ = std::os::unix::fs::symlink(base.join("gone"), root.join("dangling"));
        }
        Workspace::new(&root).unwrap()
    })
}

fuzz_target!(|data: &[u8]| {
    let path = text(data, MAX_PARSE_INPUT);
    let workspace = workspace();
    let joined = workspace.cwd().join(&path);
    for candidate in [joined.as_path(), Path::new(&path)] {
        if let Ok(resolved) = workspace.check(candidate) {
            assert!(
                workspace
                    .roots()
                    .iter()
                    .any(|root| resolved.starts_with(root)),
                "{} resolved outside the root: {}",
                candidate.display(),
                resolved.display()
            );
        }
        let _ = controls_execution(candidate);
    }
});
