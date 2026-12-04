//! Printing renderables to standard output and standard error, what the
//! print macros (`rich_println!`, `rich_eprintln!`, `rich_trace!`,
//! `rich_dbg!`) call. Public (as `rich_ext::macros`' functions were until
//! 0.1.0, #952 item 18) for printing a renderable without a macro.
//!
//! ```no_run
//! use rich::Text;
//!
//! rich_ext::stdio::print(&Text::new("to standard output"));
//! rich_ext::stdio::eprint(&Text::styled("error: to standard error", "bold red"));
//! let console = rich_ext::stdio::stderr_console(); // a terminal only when stderr is one
//! # let _ = console;
//! ```

use std::io::{IsTerminal, Write};

use rich::{Console, Renderable};

/// A console for standard error: a terminal only when stderr is one.
pub fn stderr_console() -> Console {
    Console::builder()
        .force_terminal(std::io::stderr().is_terminal())
        .build()
}

/// Print `renderable` and a newline to standard error.
pub fn eprint(renderable: &dyn Renderable) {
    let rendered = stderr_console().render_to_string(renderable);
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{rendered}");
}

/// Print `renderable` to standard output.
pub fn print(renderable: &dyn Renderable) {
    Console::new().print(renderable);
}
