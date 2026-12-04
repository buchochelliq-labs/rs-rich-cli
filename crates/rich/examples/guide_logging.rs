//! Guide: Logging and errors — run: cargo run -p rs-rich --example guide_logging [-- --svg docs/media/guide]
//!
//! The snippets in docs/guide/core/logging-and-errors.md are cut from this file;
//! the traceback ones from rs-rich-ext's `guide_traceback` example.

#[path = "guide_support/mod.rs"]
mod guide_support;

use guide_support::Shots;

// --8<-- [start:imports]
use rich::{Console, LogLevel, LogRecord, LogRender, Text, level_text};
// --8<-- [end:imports]

fn main() {
    let shots = Shots::from_args("guide_logging");
    shots.shot("records", 72, records);
    shots.shot("render", 72, log_render);
}

// --8<-- [start:records]
fn records(console: &Console) {
    // One record at a time; the time is whatever string you format.
    console.print(&LogRecord::new(LogLevel::Info, "Server starting").time("[12:00:01]"));
    console.print(
        &LogRecord::new(LogLevel::Warn, "Config file not found, using defaults")
            .time("[12:00:01]")
            .path("main.rs")
            .line(42),
    );
    console.print(
        &LogRecord::new(
            LogLevel::Error,
            "Could not bind to port 80: permission denied",
        )
        .time("[12:00:02]")
        .path("net.rs")
        .line(118),
    );
    console.print(&LogRecord::new(
        LogLevel::Debug,
        "no time column when there is no time",
    ));
}
// --8<-- [end:records]

// --8<-- [start:render]
fn log_render(console: &Console) {
    // Share one LogRender across a stream so a repeated time is blanked.
    let render = LogRender::new().show_level(true).level_width(Some(8));

    let lines = [
        (
            "[12:00:01]",
            "INFO",
            "Request 1 served in 3 ms",
            "http.rs",
            20,
        ),
        (
            "[12:00:01]",
            "INFO",
            "Request 2 served in 5 ms",
            "http.rs",
            20,
        ),
        ("[12:00:02]", "CRITICAL", "Worker 3 exited", "pool.rs", 97),
    ];
    for (time, level, message, path, line) in lines {
        let table = render.render(
            console,
            Text::new(message),
            Some(Text::new(time)),
            level_text(level), // styled with logging.level.<name>
            Some(path),
            Some(line),
            None, // or Some("/abs/path/http.rs") to hyperlink the path
        );
        console.print(&table);
    }
}
// --8<-- [end:render]
