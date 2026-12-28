//! `rich console [--socket PATH] [--trace] [-v] [-x TARGET]...` (0.0.24,
//! after `textual console`): listen on a local socket (rs-rich-ext's
//! `local_socket`: a Unix domain socket, a named pipe on Windows) and print the
//! `tracing` events an intuiTUIve app sends there (the app calls
//! `intuituive::log::install_console()` and runs with
//! `INTUITUIVE_CONSOLE=1`), so a full-screen app is debugged from a second
//! terminal. Not upstream: a binary-boundary convenience (see
//! [`docs/PORTING.md`](https://buchochelliq-labs.github.io/rs-rich-cli/PORTING/)) that reads the JSON lines `rich log` reads and shows
//! them with rs-rich-ext's event presentation.
//!
//! - The socket is only ever the user's: its directory must be the user's
//!   alone (made 0700 when it is missing, refused otherwise; on Windows
//!   made with a DACL granting the user's SID alone), the socket is
//!   created 0600 (on Windows the pipe's DACL grants the user alone, and
//!   the file at the path that names the pipe is the user's alone), a
//!   symbolic link or anything but a stale socket at the path is refused,
//!   and a connection from another user is dropped (checked by the peer's
//!   credentials where the platform has them). It is never a TCP port.
//! - What a record says is not trusted: its control and bidirectional
//!   characters are made visible, as in `rich log`, and a line is held only
//!   up to `rich log --follow`'s limit.
//! - The default socket is intuiTUIve's: `console/console.sock` in its
//!   state directory, duplicated here (the CLI does not depend on
//!   intuiTUIve) and kept the same by a test.
//! - On Unix and Windows; elsewhere (WASI) it says so and exits with a
//!   usage error.
use super::*;

use rich_ext::cli_doc::{ArgSpec, CommandSpec};

/// The target the app's inspector trace comes with.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
const TRACE_TARGET: &str = "intuituive::trace";

/// Whether the command line is `rich console …`.
pub(super) fn requested(args: &[String]) -> bool {
    subcommand_word(args) == Some("console")
}

/// The command's help: registered with the root spec in `cli_spec`.
pub(super) fn command() -> CommandSpec {
    CommandSpec::new("console")
        .about(
            "Print the tracing events an intuiTUIve app sends from another terminal (like \
             textual console): run the app with INTUITUIVE_CONSOLE=1",
        )
        .usage("console [--socket PATH] [--trace] [-v] [-x TARGET]...")
        .arg(ArgSpec::option("socket").value_name("PATH").help(
            "The socket to listen on, in a directory only you can use (on Windows the file \
             there names a named pipe; default console/console.sock in intuiTUIve's state \
             directory)",
        ))
        .arg(
            ArgSpec::flag("trace")
                .help("Show the app's inspector trace too: keys, focus, screens and signal writes"),
        )
        .arg(
            ArgSpec::flag("verbose")
                .short('v')
                .help("Show every event's fields on lines of their own"),
        )
        .arg(
            ArgSpec::option("exclude")
                .short('x')
                .value_name("TARGET")
                .multiple(true)
                .help("Leave out events whose target starts with TARGET (repeatable)"),
        )
        .example(
            "rich console",
            "Listen on the default socket; then INTUITUIVE_CONSOLE=1 cargo run --example demo",
        )
        .example(
            "rich console --trace -x hyper",
            "The app's trace too, without hyper's events",
        )
}

/// `rich console`'s arguments.
#[derive(Debug, Default, PartialEq, Eq)]
struct ConsoleArgs {
    socket: Option<std::path::PathBuf>,
    trace: bool,
    verbose: bool,
    exclude: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Parsed {
    Help,
    Run(ConsoleArgs),
}

/// Parse the words after (and the global options before) `console`.
fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "console" {
            break;
        }
        if VALUE_OPTIONS.contains(&arg.as_str()) {
            iter.next();
        }
    }
    let mut parsed = ConsoleArgs::default();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || -> Result<String, String> {
            match inline.clone() {
                Some(value) => Ok(value),
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value")),
            }
        };
        match name {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--no-color" | "--color" | "--no-config" => {}
            "--config" | "--profile" | "--report" => {
                value()?;
            }
            "--socket" => parsed.socket = Some(value()?.into()),
            "--trace" => parsed.trace = true,
            "--verbose" | "-v" => parsed.verbose = true,
            "--exclude" | "-x" => parsed.exclude.push(value()?),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Parsed::Run(parsed))
}

/// intuiTUIve's state directory, as its `state_dir("intuituive")` makes
/// it (`crates/rich-intuituive/src/state.rs`; a test keeps them the same).
fn state_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let base = if cfg!(windows) {
        var("LOCALAPPDATA").map(PathBuf::from)
    } else {
        let home = var("HOME").map(PathBuf::from);
        if cfg!(target_os = "macos") {
            home.map(|h| h.join("Library/Application Support"))
        } else {
            var("XDG_STATE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| home.map(|h| h.join(".local/state")))
        }
    };
    base.map(|dir| dir.join("intuituive"))
}

/// Where the app connects unless `INTUITUIVE_CONSOLE` names a path: in a
/// directory of its own, which only the user can use.
fn default_socket() -> Option<std::path::PathBuf> {
    state_dir().map(|dir| dir.join("console").join("console.sock"))
}

pub(super) fn dispatch(args: &[String]) -> ExitCode {
    let json = wants_json_report(args);
    let no_color = cli_spec::no_color_requested(args);
    let parsed = match parse_args(args) {
        Ok(Parsed::Run(parsed)) => parsed,
        Ok(Parsed::Help) => {
            if let Some(help) = cli_spec::subcommand_help(&["console"], no_color) {
                authoring::out(&format!("{help}\n"));
            }
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            return emit_error(
                json,
                ExitClass::Usage,
                &format!("{message} (try `rich console --help`)"),
            );
        }
    };
    let Some(path) = parsed.socket.clone().or_else(default_socket) else {
        return emit_error(
            json,
            ExitClass::Usage,
            "no state directory for the default socket: give --socket PATH",
        );
    };
    match listen(&path, &parsed, no_color) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => emit_error(json, ExitClass::Usage, &message),
    }
}

/// The event a line from the socket holds, when it is JSON and to be shown.
/// The record's text is cleaned first, as `rich log` cleans it: every
/// string, the field names included, so `--exclude` sees what is shown.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
fn read_event(line: &str, args: &ConsoleArgs) -> Option<rich_ext::event::StructuredEvent> {
    use rich_ext::log_stream::{JsonParser, LineParser};
    let mut record = JsonParser.parse(line)?;
    record.sanitize();
    let json = crate::structured_log::to_json(&record);
    if !shown(&json, args) {
        return None;
    }
    let event = crate::structured_log::event(&json);
    Some(if args.verbose {
        event.view(rich_ext::event::EventView::Expanded)
    } else {
        event
    })
}

/// The next line of `reader`, without its end: `None` at the end of the
/// stream, `Some(None)` for a line over `limit` bytes, which is read past
/// and not kept. Bytes that are not UTF-8 show as U+FFFD.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
fn read_line(
    reader: &mut impl std::io::BufRead,
    limit: usize,
) -> std::io::Result<Option<Option<String>>> {
    let mut line = Vec::new();
    let mut any = false;
    let mut whole = true;
    loop {
        let chunk = match reader.fill_buf() {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            chunk => chunk?,
        };
        if chunk.is_empty() && !any {
            return Ok(None);
        }
        any = true;
        let end = chunk.iter().position(|b| *b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        whole &= line.len() + part.len() <= limit;
        if whole {
            line.extend_from_slice(part);
        } else {
            line = Vec::new();
        }
        let ended = end.is_some() || chunk.is_empty();
        let used = end.map_or(chunk.len(), |end| end + 1);
        reader.consume(used);
        if ended {
            break;
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(
        whole.then(|| String::from_utf8_lossy(&line).into_owned()),
    ))
}

/// Whether to show an event read from the socket.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
fn shown(event: &serde_json::Value, args: &ConsoleArgs) -> bool {
    let target = event
        .get("target")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if target == TRACE_TARGET && !args.trace {
        return false;
    }
    !args
        .exclude
        .iter()
        .any(|excluded| target.starts_with(excluded.as_str()))
}

/// The socket's directory: made (with any missing parents) 0700 when it is
/// missing; else it must be a real directory, the user's, that nobody else
/// can enter or write. Nothing is loosened or tightened: a directory that
/// fails is refused, with how to fix it.
#[cfg(unix)]
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if std::fs::symlink_metadata(dir).is_err() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let shown = dir.display();
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "{shown} is not a directory (a symbolic link is refused): give --socket a path in a \
             directory only you can use"
        ));
    }
    if meta.uid() != rich_ext::local_socket::current_uid() || meta.mode() & 0o077 != 0 {
        return Err(format!(
            "{shown} must be a directory only you can use (yours, mode 700): run `chmod 700 \
             {shown}`, or give --socket a path in such a directory"
        ));
    }
    Ok(())
}

/// The socket's directory on Windows: its parents made when missing, then
/// the directory itself made with a DACL granting the user alone; an
/// existing one must be the user's with no grant to anyone else. Nothing
/// is loosened or tightened: a directory that fails is refused.
#[cfg(windows)]
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    let shown = dir.display();
    if std::fs::symlink_metadata(dir).is_err()
        && let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    rich_ext::local_socket::private_dir(dir).map_err(|e| {
        format!(
            "{e}: {shown} must be a directory only you can use (yours, granting no one else \
             access): give --socket a path in such a directory"
        )
    })
}

/// Bind the socket in a [private directory](private_dir): a symbolic link
/// at the path is refused, and so is anything but a stale socket of the
/// user's (which is replaced); on Unix the socket is made 0600 and
/// checked, on Windows the pipe's DACL grants the user alone
/// (rs-rich-ext's `LocalListener::bind`).
#[cfg(any(unix, windows))]
fn bind(path: &std::path::Path) -> Result<rich_ext::local_socket::LocalListener, String> {
    use rich_ext::local_socket::{LocalListener, is_endpoint};
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    private_dir(dir)?;
    let shown = path.display();
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!("{shown} is a symbolic link: refused"));
        }
        if !is_endpoint(path) {
            return Err(format!(
                "{shown} is not a socket of yours: refused (remove it, or give another --socket)"
            ));
        }
    }
    LocalListener::bind(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AddrInUse => format!("a console is listening on {shown} already"),
        _ => format!("cannot listen on {shown}: {e}"),
    })
}

/// Listen until interrupted, printing each connection's events as they
/// come, one connection a thread; another user's connection is dropped.
#[cfg(any(unix, windows))]
fn listen(path: &std::path::Path, args: &ConsoleArgs, no_color: bool) -> Result<(), String> {
    use std::io::{BufReader, Write};
    use std::sync::{Arc, Mutex};
    let listener = bind(path)?;
    eprintln!(
        "rich console: listening on {} (run the app with INTUITUIVE_CONSOLE=1; Ctrl+C ends)",
        path.display()
    );
    let console = Arc::new(Mutex::new(
        crate::console_builder().no_color(no_color).build(),
    ));
    let args = Arc::new(ConsoleArgs {
        socket: None,
        trace: args.trace,
        verbose: args.verbose,
        exclude: args.exclude.clone(),
    });
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if stream.peer_allowed().is_err() {
            eprintln!("rich console: refused a connection from another user");
            continue;
        }
        let (console, args) = (console.clone(), args.clone());
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            while let Ok(Some(line)) = read_line(&mut reader, crate::logs::MAX_LINE) {
                let Some(line) = line else {
                    eprintln!(
                        "rich console: a line over {} was left out",
                        crate::controls::size(crate::logs::MAX_LINE as u64)
                    );
                    continue;
                };
                let Some(event) = read_event(&line, &args) else {
                    continue;
                };
                let console = console.lock().unwrap_or_else(|e| e.into_inner());
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(console.render_export(&event).as_bytes());
                let _ = out.flush();
            }
        });
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn listen(_path: &std::path::Path, _args: &ConsoleArgs, _no_color: bool) -> Result<(), String> {
    Err("rich console needs a local socket: a Unix domain socket or a Windows named pipe".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn arguments_parse() {
        assert_eq!(
            parse_args(&words(
                "console --socket /tmp/s --trace -v -x hyper --exclude=h2"
            )),
            Ok(Parsed::Run(ConsoleArgs {
                socket: Some("/tmp/s".into()),
                trace: true,
                verbose: true,
                exclude: vec!["hyper".into(), "h2".into()],
            }))
        );
        assert_eq!(parse_args(&words("console --help")), Ok(Parsed::Help));
        assert!(parse_args(&words("console --nope")).is_err());
        assert!(requested(&words("console")));
    }

    #[test]
    fn the_trace_and_excluded_targets_are_left_out() {
        let event = |target: &str| serde_json::json!({"level": "info", "target": target});
        let plain = ConsoleArgs::default();
        assert!(shown(&event("app"), &plain));
        assert!(!shown(&event(TRACE_TARGET), &plain));
        let traced = ConsoleArgs {
            trace: true,
            exclude: vec!["hyper".into()],
            ..ConsoleArgs::default()
        };
        assert!(shown(&event(TRACE_TARGET), &traced));
        assert!(!shown(&event("hyper::client"), &traced));
    }

    #[test]
    fn records_are_cleaned_before_they_are_matched_and_shown() {
        let args = ConsoleArgs {
            exclude: vec!["ap\\u{202E}p".into()],
            ..ConsoleArgs::default()
        };
        // Escapes in the JSON, a raw C1 control and a bidirectional control,
        // in the message, the target, a key and a nested value.
        let line = "{\"level\":\"info\",\"target\":\"db\\u001b[1m\",\
                    \"message\":\"a\\u001b]0;t\\u001b\\\\\u{9b}2Jb\u{202e}\",\
                    \"k\\u001b[2J\":{\"in\\u0007\":[\"v\\u001b[2J\"]}}";
        for expanded in [false, true] {
            let args = ConsoleArgs {
                verbose: expanded,
                ..ConsoleArgs::default()
            };
            let console = crate::console_builder().width(200).no_color(true).build();
            let out = console.render_export(&read_event(line, &args).unwrap());
            assert!(
                !out.chars().any(
                    |c| (c.is_control() && c != '\n') || rich_ext::sanitize::is_bidi_control(c)
                ),
                "{out:?}"
            );
            assert!(out.contains("a␛]0;t␛\\\\u{009B}2Jb\\u{202E}"), "{out:?}");
            assert!(out.contains("k␛[2J"), "{out:?}");
        }
        // `--exclude` sees what is shown.
        assert!(read_event("{\"target\":\"ap\u{202e}p\"}", &args).is_none());
        assert!(read_event("not json", &args).is_none());
        // JSON that is no object is shown as text.
        assert!(read_event("[1, 2]", &args).is_some());
    }

    #[test]
    fn long_and_undecodable_lines_do_not_end_a_connection() {
        let mut input = b"one\n\xff\xfe\n".to_vec();
        input.extend(b"0123456789\n1234567\r\n0123456789abcdef");
        let mut reader = std::io::BufReader::with_capacity(4, &input[..]);
        let mut lines = Vec::new();
        while let Some(line) = read_line(&mut reader, 8).unwrap() {
            lines.push(line);
        }
        let line = |text: &str| Some(text.to_string());
        assert_eq!(
            lines,
            [
                line("one"),
                line("\u{fffd}\u{fffd}"),
                None,
                line("1234567"),
                None
            ]
        );
    }

    /// The default socket is intuiTUIve's: the same state directory rules
    /// and file name as `state_dir` and `default_console_socket` there.
    #[test]
    fn the_default_socket_is_intuituives() {
        const STATE: &str = include_str!("../../rich-intuituive/src/state.rs");
        const CONSOLE: &str = include_str!("../../rich-intuituive/src/log/console.rs");
        for rule in [
            "var(\"LOCALAPPDATA\")",
            "h.join(\"Library/Application Support\")",
            "var(\"XDG_STATE_HOME\")",
            ".filter(|p| p.is_absolute())",
            "h.join(\".local/state\")",
        ] {
            assert!(
                STATE.contains(rule),
                "intuiTUIve's state_dir changed: {rule}"
            );
        }
        assert!(CONSOLE.contains("state_file(\"intuituive\", \"console\")"));
        assert!(CONSOLE.contains(".map(|dir| dir.join(\"console.sock\"))"));
        assert!(CONSOLE.contains("pub const TRACE_TARGET: &str = \"intuituive::trace\";"));
        assert!(
            default_socket().is_none_or(|path| path.ends_with("intuituive/console/console.sock"))
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn the_socket_is_the_users_alone() {
        use rich_ext::local_socket::{LocalStream, check_private_dir};
        let dir = std::env::temp_dir().join(format!("rich-console-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state/console.sock");
        let listener = bind(&path).unwrap();
        check_private_dir(&dir.join("state")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(&dir.join("state")), 0o700);
        }
        // The user's own connection is let in, by its credentials.
        let client = LocalStream::connect(&path).unwrap();
        let server = listener.accept().unwrap();
        assert!(server.peer_allowed().is_ok());
        drop((client, server));
        // A second console finds the first listening.
        assert!(bind(&path).unwrap_err().contains("already"));
        drop(listener);
        // A stale socket is replaced.
        assert!(bind(&path).is_ok());
        // A file that is not a socket is never removed.
        let notes = dir.join("state/notes.sock");
        std::fs::write(&notes, "notes").unwrap();
        assert!(bind(&notes).unwrap_err().contains("not a socket"));
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "notes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An event sent on the socket is read back as a JSON line, from
    /// another thread as an app would send it.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_line_sent_arrives() {
        use std::io::{BufRead, BufReader, Write};
        let dir = std::env::temp_dir().join(format!("rich-console-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state/console.sock");
        let listener = bind(&path).unwrap();
        let sender = {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut client = rich_ext::local_socket::LocalStream::connect(&path).unwrap();
                client
                    .write_all(b"{\"level\":\"info\",\"target\":\"app\"}\n")
                    .unwrap();
            })
        };
        let server = listener.accept().unwrap();
        let line = BufReader::new(&server).lines().next().unwrap().unwrap();
        let event: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert!(shown(&event, &ConsoleArgs::default()));
        sender.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn links_files_and_shared_directories_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rich-console-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let private = dir.join("private");
        std::fs::create_dir_all(&private).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A symbolic link at the socket's path, even to a place of the
        // user's, is refused and left alone.
        let target = private.join("elsewhere");
        let link = private.join("console.sock");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(bind(&link).unwrap_err().contains("symbolic link"));
        assert!(std::fs::symlink_metadata(&link).is_ok());
        assert!(!target.exists());
        std::fs::remove_file(&link).unwrap();
        // A file that is not a socket is never removed.
        std::fs::write(&link, "notes").unwrap();
        assert!(bind(&link).unwrap_err().contains("not a socket"));
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "notes");
        std::fs::remove_file(&link).unwrap();
        // A directory others can enter or write is refused, not changed.
        let shared = dir.join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            bind(&shared.join("console.sock"))
                .unwrap_err()
                .contains("chmod 700")
        );
        let mode = std::fs::metadata(&shared).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        // A directory that is a link is refused too.
        let linked = dir.join("linked");
        std::os::unix::fs::symlink(&private, &linked).unwrap();
        assert!(
            bind(&linked.join("console.sock"))
                .unwrap_err()
                .contains("symbolic link")
        );
        // In a private directory, it binds 0600.
        let listener = bind(&private.join("console.sock")).unwrap();
        let mode = std::fs::metadata(private.join("console.sock"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        drop(listener);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
