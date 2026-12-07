//! The programs the system opens things with: the user's editor and the
//! system's opener (a link in a browser, a file in its default app). Each
//! is a [`Command`] still to be given its arguments and run, so the caller
//! decides how: a link's opener in the background, an editor through a
//! handoff of the terminal ([`Ctx::handoff_then`](crate::Ctx::handoff_then)).
//!
//! Generic: any app opens links and edits text, so these are in the core;
//! the `files` feature's [opener rules](crate::files) pick between them by
//! file type. Moved here from rs-rich-ext's `open` module in 0.1.0.
//!
//! ```
//! let mut command = intuituive::open::system_opener();
//! command.arg("https://example.com");
//! // command.spawn() opens it.
//! # let _ = command;
//! ```

use std::process::Command;

/// The program and arguments in `$VAR`, split at spaces, else `fallback`.
fn command_from(var: &str, fallback: &str) -> Command {
    let line = std::env::var(var)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string());
    let mut words = line.split_whitespace();
    let mut command = Command::new(words.next().unwrap_or(fallback));
    command.args(words);
    command
}

/// The system's opener: `$OPENER` (a program and its arguments), else
/// `xdg-open`, `open` on macOS, `explorer` on Windows. Add the file.
///
/// No shell reads the argument: on Windows the opener is not run through
/// `cmd`, whose own parsing would read `&`, `|` or `%NAME%` in a link or
/// a file name.
pub fn system_opener() -> Command {
    if cfg!(windows) {
        command_from("OPENER", "explorer")
    } else if cfg!(target_os = "macos") {
        command_from("OPENER", "open")
    } else {
        command_from("OPENER", "xdg-open")
    }
}

/// `$EDITOR` (a program and its arguments), else `vi` (Notepad on
/// Windows). Add the files.
pub fn editor() -> Command {
    command_from("EDITOR", if cfg!(windows) { "notepad" } else { "vi" })
}
