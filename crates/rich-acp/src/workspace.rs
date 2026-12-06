//! [`Workspace`]: a session's root set, and the checks that keep the agent's
//! file and terminal requests inside it.
//!
//! The protocol leaves enforcement to the client: "check the resolved path
//! at the time of use, compare paths by component, and fail closed". That
//! is what [`Workspace::check`] does.

use std::io;
use std::path::{Component, Path, PathBuf};

use crate::error::RpcError;

/// The directories a session may touch: its working directory first, then
/// any the user added. Every root is kept resolved (symbolic links
/// followed), so a check compares real paths.
///
/// # What the workspace checks
///
/// [`check`](Workspace::check) guards the names an agent gives:
///
/// - the path must be absolute;
/// - an existing path is resolved whole by the operating system, so
///   symbolic links and `..` are followed;
/// - a path that does not exist yet is resolved through its nearest
///   existing ancestor, and may not hold `.` or `..` in the part that does
///   not exist;
/// - a dangling symbolic link is refused, since writing through it could
///   create a file anywhere;
/// - the result is compared with each root by component (`/root-not` is
///   not inside `/root`). On Windows the resolved path is verbatim
///   (`\?\`), so trailing dots, spaces and device names in a new name are
///   taken literally.
///
/// It is not a boundary against processes:
///
/// - **Concurrent changes.** A path is checked, then used by name: a
///   component swapped for a symbolic link in between is followed. Any
///   process that can write in the workspace can do this, the agent itself
///   included, and ACP's agent runs unsandboxed anyway.
/// - **Hard links** inside a root to a file outside it are not detected.
/// - **Special files.** A FIFO or a device inside a root passes the check;
///   the [`fs`](crate::fs) helpers refuse anything that is not a regular
///   file.
/// - **Size.** The check reads nothing;
///   [`FsOptions`](crate::fs::FsOptions) bounds the reads.
/// - **Sessions.** A workspace serves every session it is given to: an app
///   with sessions in different directories maps each to its own.
///
/// ```
/// use rich_acp::Workspace;
///
/// let workspace = Workspace::new(std::env::temp_dir())?;
/// let inside = workspace.cwd().join("new/file.txt");
/// assert!(workspace.check(&inside).is_ok());
/// assert!(!workspace.contains(&workspace.cwd().join("../outside.txt")));
/// assert!(!workspace.contains(std::path::Path::new("relative.txt")));
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    roots: Vec<PathBuf>,
}

impl Workspace {
    /// A workspace rooted at `cwd`, which must exist.
    pub fn new(cwd: impl AsRef<Path>) -> io::Result<Workspace> {
        Ok(Workspace {
            roots: vec![cwd.as_ref().canonicalize()?],
        })
    }

    /// Adds another root, which must exist.
    pub fn with_root(mut self, dir: impl AsRef<Path>) -> io::Result<Workspace> {
        self.roots.push(dir.as_ref().canonicalize()?);
        Ok(self)
    }

    /// The roots, resolved; the first is the working directory.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The working directory (the first root), resolved.
    pub fn cwd(&self) -> &Path {
        &self.roots[0]
    }

    /// Resolves `path` and checks it is inside a root. The path must be
    /// absolute. An existing path is resolved whole; a path that does not
    /// exist yet (a file to create) is resolved through its nearest
    /// existing ancestor, and the rest may not climb with `..`. Anything
    /// that cannot be resolved, or lands outside every root, is refused
    /// with "invalid params".
    pub fn check(&self, path: &Path) -> Result<PathBuf, RpcError> {
        if !path.is_absolute() {
            return Err(RpcError::invalid_params(format!(
                "the path is not absolute: {}",
                path.display()
            )));
        }
        let resolved = resolve(path).ok_or_else(|| {
            RpcError::invalid_params(format!("the path cannot be resolved: {}", path.display()))
        })?;
        if self.roots.iter().any(|root| resolved.starts_with(root)) {
            Ok(resolved)
        } else {
            Err(RpcError::invalid_params(format!(
                "the path is outside the workspace: {}",
                path.display()
            )))
        }
    }

    /// Whether `path` resolves to a place inside a root.
    pub fn contains(&self, path: &Path) -> bool {
        self.check(path).is_ok()
    }
}

/// Resolves an absolute path: the longest existing prefix through the file
/// system, the rest as plain names. A name that is there but does not
/// resolve (a dangling symlink, or one this process may not follow) fails
/// closed: following it on a write could create a file anywhere.
fn resolve(path: &Path) -> Option<PathBuf> {
    if let Ok(real) = path.canonicalize() {
        return Some(real);
    }
    if path.symlink_metadata().is_ok() {
        return None;
    }
    let mut rest = Vec::new();
    let mut base = path;
    loop {
        let name = base.file_name()?;
        rest.push(name.to_owned());
        base = base.parent()?;
        let Ok(real) = base.canonicalize() else {
            if base.symlink_metadata().is_ok() {
                return None;
            }
            continue;
        };
        let mut resolved = real;
        for name in rest.iter().rev() {
            resolved.push(name);
        }
        // `file_name` skips `..` and `.` only at the end; refuse any left
        // inside the part that does not exist yet.
        let tail = path.strip_prefix(base).ok()?;
        if tail
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return None;
        }
        return Some(resolved);
    }
}

/// Files whose change can run code or change what the user is asked: version
/// control hooks and settings, editor and agent settings, MCP configuration,
/// environment loaders. A client should ask the user before the agent
/// writes one, even with writes allowed. Advisory: a predicate the client
/// asks, not a gate the connection enforces.
///
/// Names match as a case-insensitive file system opens them: in any case
/// (ASCII, plus the few other letters that case-fold to ASCII ones on APFS
/// or NTFS, such as `ſ` and `ı`), without the trailing dots and spaces
/// Windows drops, and without an NTFS stream name (`name:stream`). The list
/// is a promise that only grows: a minor release may add a name, never
/// remove one.
pub fn controls_execution(path: &Path) -> bool {
    const DIRS: &[&str] = &[
        ".git", ".hg", ".svn", ".vscode", ".idea", ".zed", ".cursor", ".claude", ".gemini",
        ".codex", ".github",
    ];
    const FILES: &[&str] = &[
        ".mcp.json",
        ".envrc",
        ".gitattributes",
        ".gitmodules",
        ".npmrc",
        ".pre-commit-config.yaml",
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
    ];
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            continue;
        };
        let Some(name) = name.to_str() else {
            continue;
        };
        // Compared as a case-insensitive file system would open it, and
        // with the trailing dots and spaces Windows drops: a directory the
        // agent creates as `.Claude.` is `.claude` to everything that reads it.
        // What follows a `:` names an NTFS stream of the file or directory
        // before it (`.mcp.json::$DATA` is `.mcp.json`'s own contents).
        let name = name.split(':').next().unwrap_or(name);
        let name = fold(name.trim_end_matches(['.', ' ']));
        let listed = |names: &[&str]| names.iter().any(|n| n.eq_ignore_ascii_case(&name));
        if components.peek().is_some() {
            if listed(DIRS) {
                return true;
            }
        } else if listed(FILES) {
            return true;
        }
    }
    false
}

/// `name` with the non-ASCII letters that case-insensitive file systems may
/// fold to ASCII ones written as those: the long s and the Kelvin sign,
/// the dotless and dotted i, and the Latin ligatures (APFS folds with
/// Unicode's case folding; NTFS's table maps the dotless i). Every listed
/// name is ASCII, so nothing else can match one.
fn fold(name: &str) -> String {
    let mut folded = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '\u{017F}' => folded.push('s'),
            '\u{212A}' => folded.push('k'),
            '\u{0131}' | '\u{0130}' => folded.push('i'),
            '\u{FB00}' => folded.push_str("ff"),
            '\u{FB01}' => folded.push_str("fi"),
            '\u{FB02}' => folded.push_str("fl"),
            '\u{FB03}' => folded.push_str("ffi"),
            '\u{FB04}' => folded.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => folded.push_str("st"),
            c => folded.push(c),
        }
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rich-acp-ws-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inside")).unwrap();
        dir
    }

    #[test]
    fn inside_outside_and_new_files() {
        let dir = scratch("basic");
        let workspace = Workspace::new(dir.join("inside")).unwrap();
        let root = workspace.cwd().to_path_buf();
        assert!(workspace.contains(&root.join("new.txt")));
        assert!(workspace.contains(&root.join("a/b/new.txt")));
        assert!(!workspace.contains(&root.join("../outside.txt")));
        assert!(!workspace.contains(&root.join("a/../../outside.txt")));
        assert!(!workspace.contains(Path::new("relative.txt")));
        assert!(!workspace.contains(&dir.join("inside-not")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_are_refused() {
        let dir = scratch("link");
        std::fs::create_dir_all(dir.join("secret")).unwrap();
        std::os::unix::fs::symlink(dir.join("secret"), dir.join("inside/escape")).unwrap();
        let workspace = Workspace::new(dir.join("inside")).unwrap();
        assert!(!workspace.contains(&workspace.cwd().join("escape/key")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlinks_are_refused() {
        // A link to a file that does not exist yet, outside the workspace:
        // following it on a write would create that file.
        let dir = scratch("dangling");
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::os::unix::fs::symlink(dir.join("outside/new.txt"), dir.join("inside/link")).unwrap();
        std::os::unix::fs::symlink(dir.join("outside/gone"), dir.join("inside/dir")).unwrap();
        let workspace = Workspace::new(dir.join("inside")).unwrap();
        assert!(!workspace.contains(&workspace.cwd().join("link")));
        assert!(!workspace.contains(&workspace.cwd().join("dir/new.txt")));
        assert!(!dir.join("outside/new.txt").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn execution_controlling_files() {
        assert!(controls_execution(Path::new("/w/.git/hooks/pre-commit")));
        assert!(controls_execution(Path::new("/w/.mcp.json")));
        assert!(controls_execution(Path::new("/w/.vscode/settings.json")));
        assert!(!controls_execution(Path::new("/w/src/main.rs")));
        assert!(!controls_execution(Path::new("/w/.git")));
    }

    #[test]
    fn execution_controlling_names_match_as_the_file_system_does() {
        // A case-insensitive file system (Windows, macOS by default) opens
        // `.CLAUDE/settings.json` as `.claude/settings.json`, and Windows
        // drops trailing dots and spaces from a name it creates.
        assert!(controls_execution(Path::new("/w/.GIT/hooks/pre-commit")));
        assert!(controls_execution(Path::new("/w/.Claude/settings.json")));
        assert!(controls_execution(Path::new("/w/claude.md")));
        assert!(controls_execution(Path::new("/w/.MCP.json")));
        assert!(controls_execution(Path::new("/w/.claude./settings.json")));
        assert!(controls_execution(Path::new("/w/.mcp.json ")));
        assert!(controls_execution(Path::new("/w/.mcp.json::$DATA")));
        assert!(controls_execution(Path::new("/w/CLAUDE.md:x")));
        assert!(controls_execution(Path::new(
            "/w/.claude::$INDEX_ALLOCATION/settings.json"
        )));
        assert!(!controls_execution(Path::new("/w/claude.md.bak")));
        assert!(!controls_execution(Path::new("/w/.gitx/config")));
    }

    #[test]
    fn letters_that_fold_to_ascii_are_folded() {
        // A name that does not exist yet keeps the agent's spelling, and a
        // case-insensitive file system may open it as the listed one.
        assert!(controls_execution(Path::new("/w/.v\u{17F}code/tasks.json")));
        assert!(controls_execution(Path::new("/w/.mcp.j\u{17F}on")));
        assert!(controls_execution(Path::new(
            "/w/.g\u{131}t/hooks/pre-commit"
        )));
        assert!(controls_execution(Path::new(
            "/w/.pre-commit-con\u{FB01}g.yaml"
        )));
        assert!(controls_execution(Path::new("/w/AGENT\u{17F}.md")));
        assert!(!controls_execution(Path::new("/w/.v\u{17F}code")));
    }

    #[test]
    fn a_new_execution_controlling_directory_is_seen_through_check() {
        // What the bridge does: resolve the agent's path, then ask about the
        // resolved one. A directory that does not exist yet keeps the
        // agent's spelling, whatever its case.
        let dir = scratch("case");
        let workspace = Workspace::new(dir.join("inside")).unwrap();
        let path = workspace.cwd().join(".CLAUDE").join("settings.json");
        let resolved = workspace.check(&path).unwrap();
        assert!(controls_execution(&resolved));
        let _ = std::fs::remove_dir_all(dir);
    }
}
