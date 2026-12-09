//! A file manager's components, behind the off-by-default `files` feature:
//! what rebuilding [Yazi](https://github.com/sxyazi/yazi) by hand
//! ([`examples/files.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-intuituive-v0.1.0/crates/rich-intuituive/examples/files.rs)) took a few hundred lines each to write. A plugin:
//! each component with a generic shape underneath is that core component
//! with a file system plugged in ([`miller`] on
//! [`miller_of`](crate::miller::miller_of), [`tasks`] on [`jobs`](crate::jobs),
//! [`finder`] on [`fuzzy_list`](crate::finder::fuzzy_list), [`preview`]
//! on [`preview_of`](crate::preview_of), [`tabs`] on
//! [`tab_set`](crate::widgets::tab_set()), [`selection`] on
//! [`multi_select`](crate::select::multi_select), [`path_crumb`] on
//! [`breadcrumb`](crate::widgets::breadcrumb)).
//!
//! - [`dir_model`]: a directory's entries as signals, sorted and filtered,
//!   read again on [`refresh`](DirModel::refresh), followed on disk with
//!   the `watch` feature (`DirModel::watch`), and typed by their first
//!   bytes in the background ([`DirModel::sniff`]).
//! - [`file_list`]: a lazy list of entries as Yazi draws them: icon, type
//!   colour, marker, find highlights, a git sign and a line mode
//!   ([`Linemode`]) at the right.
//! - [`preview`]: a pane that loads a preview of a path off the app's
//!   thread and picks how to show it by type: a directory's entries,
//!   highlighted text, an image (`art` feature), an archive's listing
//!   (`archive` feature), a hex dump of anything else. Stale results are
//!   dropped.
//! - [`miller`]: Miller columns, the parent, the current directory and the
//!   preview over one cursor, with remembered positions, clicks that
//!   navigate and Yazi's movement keys ([`Miller::navigation`], or your
//!   own wording with [`Miller::navigation_with`]); a search's results
//!   listed as a level of their own ([`Miller::show_search`]).
//! - [`open_with`]: runs one of the [openers](crate::files::open)
//!   (Yazi's `[open]` rules): an editor gets the terminal through a
//!   handoff, the system's opener runs in the background.
//! - [`tasks`] and [`tasks_panel`]: copies, moves, deletes, trashing and
//!   extraction as background jobs with progress, cancellable (Yazi's
//!   `w`).
//! - [`finder`]: a fuzzy finder over a directory walk whose results stream
//!   in while the walk goes on (Yazi's `z` over fd and fzf), titled and
//!   bordered with [`finder_with`].
//! - [`tabs`]: tabs over Miller's columns, each with its directory and a
//!   back/forward history (on the core's [`tab_set`](crate::widgets::tab_set()) and
//!   [`history`](crate::history)).
//! - [`selection`] and [`Yank`]: what actions act on
//!   ([`Miller::targets`]), on the core's
//!   [`multi_select`](crate::select::multi_select), one per tab with [`tabs`];
//!   files yanked to paste, or to link ([`Yank::link`]).
//! - [`frecency`]: directories ranked by visits, kept across sessions
//!   (Yazi's `Z` over zoxide), on the core's
//!   [`FrecencyStore`](crate::state::FrecencyStore).
//! - [`search`]: a search by name or content (`fd`, `rg`, else a walk)
//!   whose results Miller lists ([`Miller::show_search`]).
//! - [`spot`], [`bulk_rename`] and [`shell`]: a file's details, renaming
//!   in `$EDITOR`, a command on the selection.
//! - [`pick_file`]: a file picker, Miller's columns in a modal;
//!   [`pick_files`] picks several, marked with Space or Tab.
//! - [`path_crumb`]: a path as a header, the home directory as `~`.
//! - [`git_status`]: `git status` per file, loaded in the background
//!   (opt-in: it runs git, which reads the repository's configuration).
//! - The core's [`hex_view`](crate::widgets::hex_view) shows any bytes,
//!   a file's among them, as a scrolling hex dump.
//!
//! The parts that need no terminal are modules of their own, moved here
//! from rs-rich-ext in 0.1.0: [`filetype`] (icons, colours, MIME types),
//! [`listing`] (entries, sorting, a tree walk), [`open`] (opener rules),
//! [`file_ops`] (copy, move, delete with progress), [`trash`] (the
//! FreeDesktop trash), [`git`] (status per file), [`fs`] (local times,
//! owners) and `archive` (tar and zip listing and extraction; `archive`
//! feature). The editor and the system's opener are the core's
//! ([`crate::open`]).
//!
//! # Input from the disk
//!
//! A directory being shown is not trusted: its names, its files and what
//! is inside them may have been made by someone else (an archive, a
//! download, a shared drive).
//!
//! - Names are shown, never obeyed: controls and invisible format
//!   characters are drawn as stand-ins, markup is escaped, and every
//!   action uses the name on disk ([`listing::Entry::file_name`]).
//! - Previews open regular files and directories only: a FIFO, a socket or
//!   a device is described by its type. They read at most 256 KiB of a
//!   file, list at most [`listing::MAX_DIR_ENTRIES`] entries of a
//!   directory and the first 1,000 entries (or 64 MiB) of an archive.
//! - An external previewer ([`Previewer::command`]) gets the path as one
//!   argument (`./` before a relative one that starts with `-`); at most
//!   [`MAX_PREVIEWER_OUTPUT`] of its output is read, and its files go in a
//!   directory of this process's own (made new, mode 0700 on Unix),
//!   removed when the last preview pane goes or a signal ends the process.
//! - Shell commands ([`shell`], [`open::Launch::Shell`]) get paths as
//!   arguments on Unix (`"$@"`), and quoted for `cmd` on Windows, where a
//!   name's `&`, `|`, `%NAME%` and the like stay part of the name.
//! - No component runs git unless the app calls [`git_status`].
//! - A mount's trash ([`trash`]) lists only items whose path stays inside
//!   the mount; a restore never replaces a file. On Windows, [`trash::send`]
//!   refuses a drive with no Recycle Bin rather than deleting for good.
//! - Archives (`archive`) are extracted inside their destination only,
//!   without links, and within a size and an entry count.
//!
//! ```
//! use intuituive::files::miller;
//! use intuituive::prelude::*;
//!
//! let dir = std::env::temp_dir().join(format!("intuituive-files-doc-{}", std::process::id()));
//! std::fs::create_dir_all(dir.join("docs")).unwrap();
//! std::fs::write(dir.join("notes.txt"), "hello").unwrap();
//! let start = dir.clone();
//! let app = App::new(move || {
//!     let columns = miller(start.clone());
//!     columns.navigation(columns.view()).on_key("q", |cx| cx.quit())
//! })
//! .wait_for_tasks(true);
//! let screen = app.render_with(&["j", "q"], 60, 4).unwrap();
//! assert!(screen[1].contains("notes.txt") && screen[0].contains("hello"));
//! # std::fs::remove_dir_all(&dir).ok();
//! ```

// The plumbing under the components, which needs no terminal (moved
// here from rs-rich-ext in 0.1.0, #952).
#[cfg_attr(docsrs, doc(cfg(feature = "archive")))]
#[cfg(feature = "archive")]
pub mod archive;
pub mod file_ops;
pub mod filetype;
pub mod fs;
pub mod git;
pub mod listing;
pub mod open;
pub mod trash;

mod crumb;
mod dir_tree;
mod finder;
mod frecency;
mod markdown;
mod miller;
mod model;
mod open_with;
mod pick;
mod preview;
mod row;
mod search;
mod select;
mod shell;
mod spot;
mod tabs;
mod tasks;

use std::sync::atomic::Ordering;

pub use crumb::{home_dir, path_crumb, path_crumb_at, path_parts};
pub use dir_tree::{DirTreeView, dir_tree};
pub use finder::{Finder, finder, finder_with, path_completer};
pub use frecency::{DirVisit, Frecency, frecency, frecency_at, frecency_dir};
pub use markdown::markdown_loader;
pub use miller::{Miller, MillerOptions, miller};
pub use model::{DirModel, dir_model, dir_model_with, git_status};
pub use open_with::{open_with, open_with_tasks, opener_rules};
pub use pick::{pick_file, pick_files};
pub use preview::{
    BinaryPreview, MAX_PREVIEWER_OUTPUT, Preview, PreviewOptions, PreviewSettings, Previewer,
    load_preview, preview,
};
pub use row::{
    EntryLook, FileListOptions, Linemode, Marker, coloured_permissions, entry_markup, file_list,
    linemode_cell,
};
pub use search::{Search, SearchKind, search};
pub use select::{Yank, selection};
pub use shell::{ShellOptions, bulk_rename, shell, shell_command};
pub use spot::{spot, spot_facts};
pub use tabs::{FileTab, FileTabs, tabs};
pub use tasks::{Job, Tasks, tasks, tasks_panel, tasks_panel_with};

use crate::reactive::{Proxy, Runtime};

/// Run `work` on a thread of its own with a [`Proxy`] to deliver what it
/// finds, counted as a [task](crate::spawn) until it returns, so
/// [`App::wait_for_tasks`](crate::App::wait_for_tasks) waits for it.
pub(crate) fn background(what: &str, work: impl FnOnce(Proxy) + Send + 'static) {
    let runtime = Runtime::current_for(what);
    let proxy = runtime.proxy();
    let tasks = runtime.tasks.clone();
    tasks.fetch_add(1, Ordering::SeqCst);
    crate::clock::off_thread(move || {
        // Counted done however the work ends, a panic included.
        struct Done(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let _done = Done(tasks);
        work(proxy);
    });
}
