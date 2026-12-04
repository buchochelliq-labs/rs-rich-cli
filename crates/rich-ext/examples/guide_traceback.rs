//! Guide: Logging and errors (tracebacks) — run: cargo run -p rs-rich-ext --example guide_traceback [-- --svg docs/media/guide]
//!
//! The traceback snippets in docs/guide/core/logging-and-errors.md are cut
//! from this file. `Traceback` lives in rs-rich-ext: it renders Rust errors,
//! not a port of upstream's Python tracebacks.

#[path = "guide_support/mod.rs"]
mod guide_support;

use std::fmt;

use guide_support::Shots;

// --8<-- [start:imports]
use rich::Console;
use rich_ext::Traceback;
// --8<-- [end:imports]

fn main() {
    // The shots keep the logging page's names.
    let shots = Shots::from_args("guide_logging");
    shots.shot("traceback", 72, traceback);
    shots.shot("panic", 72, panic_message);
    if !shots.is_svg() {
        panic_hook();
        let _ = std::panic::catch_unwind(|| panic!("demo panic, caught"));
        let _ = std::panic::take_hook(); // back to the default hook
    }
}

// --8<-- [start:traceback]
#[derive(Debug)]
struct ConfigError {
    path: String,
    source: std::io::Error,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not load config from {}", self.path)
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn load_config() -> Result<String, ConfigError> {
    Err(ConfigError {
        path: "/etc/app/config.toml".into(),
        source: std::io::Error::new(std::io::ErrorKind::NotFound, "No such file or directory"),
    })
}

fn traceback(console: &Console) {
    if let Err(error) = load_config() {
        // The message, then each `source()` as a "Caused by:" line.
        console.print(&Traceback::new(&error));
    }
}
// --8<-- [end:traceback]

// --8<-- [start:panic]
fn panic_message(console: &Console) {
    // Any string works, e.g. a message captured by a panic hook.
    console.print(&Traceback::from_message(
        "index out of bounds: the len is 3 but the index is 7",
    ));
}
// --8<-- [end:panic]

// --8<-- [start:hook]
fn panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_string());
        let location = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        Console::new().print(&Traceback::from_message(format!("{message}{location}")));
    }));
}
// --8<-- [end:hook]
