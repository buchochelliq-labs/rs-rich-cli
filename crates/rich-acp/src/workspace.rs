//! [`Workspace`]: a session's root set, and the checks that keep the agent's
//! file and terminal requests inside it.
//!
//! The protocol leaves enforcement to the client: "check the resolved path
//! at the time of use, compare paths by component, and fail closed". That
//! is what [`Workspace::check`] does.

use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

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
///   taken literally;
/// - on Windows, a path on a network share or a device that no root is on
///   is refused before anything is asked of the file system, so naming one
///   contacts no other machine.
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
        let outside = || {
            RpcError::invalid_params(format!(
                "the path is outside the workspace: {}",
                path.display()
            ))
        };
        let roots: Vec<_> = self.roots.iter().map(|root| prefix(root)).collect();
        if !may_resolve(prefix(path), &roots) {
            return Err(outside());
        }
        let resolved = resolve(path).ok_or_else(|| {
            RpcError::invalid_params(format!("the path cannot be resolved: {}", path.display()))
        })?;
        if self.roots.iter().any(|root| resolved.starts_with(root)) {
            Ok(resolved)
        } else {
            Err(outside())
        }
    }

    /// Whether `path` resolves to a place inside a root.
    pub fn contains(&self, path: &Path) -> bool {
        self.check(path).is_ok()
    }
}

/// The Windows prefix `path` starts with (`C:`, `\\server\share`); `None`
/// on other systems.
fn prefix(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next()? {
        Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

/// Whether a path starting with `prefix` may be resolved, for a workspace
/// whose roots start with `roots`: on a drive, always; on a network share or
/// a device, only one a root is on. Resolving any other would contact the
/// machine it names, with the user's credentials, before it is refused.
fn may_resolve(prefix: Option<Prefix<'_>>, roots: &[Option<Prefix<'_>>]) -> bool {
    fn place(prefix: Prefix<'_>) -> Option<(u8, String, String)> {
        let name = |s: &std::ffi::OsStr| s.to_string_lossy().to_lowercase();
        match prefix {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => None,
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                Some((0, name(server), name(share)))
            }
            Prefix::DeviceNS(device) => Some((1, name(device), String::new())),
            Prefix::Verbatim(other) => Some((2, name(other), String::new())),
        }
    }
    match prefix.and_then(place) {
        None => true,
        wanted => roots.iter().any(|root| root.and_then(place) == wanted),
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
        ".git",
        ".hg",
        ".svn",
        ".vscode",
        ".idea",
        ".zed",
        ".cursor",
        ".claude",
        ".gemini",
        ".codex",
        ".github",
        ".husky",
        ".devcontainer",
        ".cargo",
        ".windsurf",
        ".clinerules",
        ".opencode",
        ".circleci",
    ];
    const FILES: &[&str] = &[
        // A worktree's or submodule's: it names the repository in use.
        ".git",
        ".mcp.json",
        ".envrc",
        ".gitattributes",
        ".gitmodules",
        ".npmrc",
        ".pre-commit-config.yaml",
        ".pre-commit-config.yml",
        ".gitlab-ci.yml",
        ".devcontainer.json",
        ".yarnrc",
        ".yarnrc.yml",
        ".pnpmfile.cjs",
        ".cursorrules",
        ".windsurfrules",
        ".clinerules",
        "AGENTS.md",
        "CLAUDE.md",
        "CLAUDE.local.md",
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
        // A worktree's `.git` is a file naming the repository it uses.
        assert!(controls_execution(Path::new("/w/.git")));
        for listed in [
            ".husky/pre-commit",
            ".devcontainer/devcontainer.json",
            ".cargo/config.toml",
            ".cursorrules",
            "CLAUDE.local.md",
            ".pre-commit-config.yml",
        ] {
            assert!(
                controls_execution(&Path::new("/w").join(listed)),
                "{listed}"
            );
        }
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

    /// The decision made before a path is resolved, over the parts Windows
    /// reads from it: the same on every platform.
    #[test]
    fn only_a_roots_own_share_or_device_is_resolved() {
        use std::ffi::OsStr;
        let s = OsStr::new;
        let disk = Prefix::VerbatimDisk(b'C');
        let share = Prefix::VerbatimUNC(s("server"), s("work"));
        // A drive is local (or mapped by the user), whatever the roots.
        assert!(may_resolve(None, &[None]));
        assert!(may_resolve(Some(Prefix::Disk(b'D')), &[Some(disk)]));
        assert!(may_resolve(
            Some(Prefix::VerbatimDisk(b'D')),
            &[Some(share)]
        ));
        // A share: only one a root is on, however it is spelled.
        let unc = |server, name| Some(Prefix::UNC(s(server), s(name)));
        assert!(!may_resolve(unc("other", "x"), &[Some(disk)]));
        assert!(!may_resolve(unc("server", "x"), &[Some(share)]));
        assert!(may_resolve(
            unc("SERVER", "Work"),
            &[Some(disk), Some(share)]
        ));
        // A device, or another verbatim name, never by itself.
        assert!(!may_resolve(
            Some(Prefix::DeviceNS(s("pipe"))),
            &[Some(disk)]
        ));
        assert!(!may_resolve(
            Some(Prefix::Verbatim(s("pictures"))),
            &[Some(disk)]
        ));
        let volume = Prefix::Verbatim(s("Volume{1}"));
        assert!(may_resolve(Some(volume), &[Some(volume)]));
    }

    #[cfg(windows)]
    #[test]
    fn a_path_on_another_host_is_refused_unresolved() {
        let dir = scratch("unc");
        let workspace = Workspace::new(dir.join("inside")).unwrap();
        for path in [
            r"\\host.invalid\share\a",
            r"\\?\UNC\host.invalid\share\a",
            r"\\.\pipe\a",
        ] {
            let refused = workspace.check(Path::new(path)).unwrap_err();
            assert!(refused.message.contains("outside"), "{path}: {refused}");
        }
        let _ = std::fs::remove_dir_all(dir);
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
