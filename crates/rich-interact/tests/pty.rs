//! In a real PTY: the terminal is restored after every way out (#489) —
//! finishing, Ctrl+C, a panic, and after handing the terminal to another
//! program. A second session started inside the first is refused and
//! leaves the first one's terminal as it was.
//!
//! The test binary runs itself as the child (`child` below, which does
//! nothing unless `INTERACT_CHILD` is set), inside `sh`, and runs `stty -a`
//! afterwards in the same terminal: raw mode left on would show as
//! `-icanon -echo`. A vt100 emulator follows the screen for the rest (the
//! alternate screen, the cursor, mouse reporting).
#![cfg(unix)]

mod support;

use std::process::Command;

use rich_interact::policy::Policy;
use rich_interact::{
    Component, Context, Event, Flow, KeyCode, Output, RunOptions, SessionOptions, View, run,
};
use support::{Pty, assert_restored, child_pid, suspends_and_resumes};

/// The child's component: `enter` (or `d`) finishes, `p` panics, `e` hands the
/// terminal to `sh -c 'echo handed-off'`, `n` runs another component from
/// inside this one.
struct Child {
    returned: Option<Option<i32>>,
    nested: Option<String>,
    /// The last key let go, from a terminal with the kitty protocol.
    released: Option<String>,
}

fn child_options() -> RunOptions {
    RunOptions::default()
        .policy(Policy::default().interactive(Some(true)))
        .session(
            SessionOptions::default()
                .alternate_screen(true)
                .mouse(true)
                .bracketed_paste(true),
        )
}

impl Component for Child {
    type Output = String;

    fn handle(&mut self, event: &Event, _: &Context<'_>) -> Flow<String> {
        match event {
            Event::Returned(code) => self.returned = Some(*code),
            Event::KeyUp(key) => self.released = Some(key.to_string()),
            Event::Key(key) => match key.code {
                // `d` too: typed while the process is stopped, in cooked
                // mode, Enter arrives as `\n` (Ctrl+J in raw mode).
                KeyCode::Enter | KeyCode::Char('d') => return Flow::Done("finished".into()),
                KeyCode::Char('p') => panic!("child panics on purpose"),
                KeyCode::Char('n') => {
                    let inner = Child {
                        returned: None,
                        nested: None,
                        released: None,
                    };
                    let kind = run(inner, &child_options()).map_err(|error| match error {
                        rich_interact::Error::Io(error) => format!("{:?}", error.kind()),
                        other => other.to_string(),
                    });
                    let raw = crossterm::terminal::is_raw_mode_enabled().unwrap();
                    self.nested = Some(format!("nested {kind:?} raw {raw}"));
                }
                KeyCode::Char('e') => {
                    let mut command = Command::new("sh");
                    command.args(["-c", "echo handed-off"]);
                    return Flow::Handoff(command);
                }
                _ => {}
            },
            _ => {}
        }
        Flow::Continue
    }

    fn render(&self, context: &Context<'_>) -> View {
        let text = match (&self.nested, self.returned) {
            (Some(nested), _) => nested.clone(),
            (None, Some(code)) => format!("back from handoff {code:?}"),
            (None, None) => format!("child ready pid {}.", std::process::id()),
        };
        let text = match &self.released {
            Some(key) => format!("{text} released {key}!"),
            None => text,
        };
        View::new(context.markup(&text))
    }
}

#[test]
fn child() {
    if std::env::var_os("INTERACT_CHILD").is_none() {
        return;
    }
    let child = Child {
        returned: None,
        nested: None,
        released: None,
    };
    let mut options = child_options();
    let mode = std::env::var("INTERACT_CHILD").unwrap_or_default();
    if mode == "piped" {
        options.session.output = Output::Stderr;
    }
    // The application's own SIGTERM handler, installed before the session.
    let handled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if mode == "app-handler" {
        signal_hook::flag::register(signal_hook::consts::SIGTERM, handled.clone()).unwrap();
    }
    if mode == "nohup" {
        ignore_sighup();
    }
    let before = dispositions();
    let outcome = run(child, &options);
    println!("OUTCOME {outcome:?}");
    println!("HANDLERS BACK {}", dispositions() == before);
    if mode == "app-handler" {
        println!(
            "APP HANDLED {}",
            handled.load(std::sync::atomic::Ordering::SeqCst)
        );
    }
}

/// The handlers of the signals a session handles, as addresses.
#[allow(unsafe_code)] // reading dispositions with sigaction has no preconditions.
fn dispositions() -> Vec<usize> {
    [
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGQUIT,
        libc::SIGINT,
        libc::SIGTSTP,
    ]
    .into_iter()
    .map(|signal| {
        let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
        unsafe { libc::sigaction(signal, std::ptr::null(), &mut current) };
        current.sa_sigaction
    })
    .collect()
}

/// SIGHUP ignored, as `nohup` leaves it.
#[allow(unsafe_code)] // setting a disposition to SIG_IGN has no preconditions.
fn ignore_sighup() {
    unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
}

/// SIGINT from outside (`kill -INT`; Ctrl+C is a key in raw mode) gives
/// the terminal back before the default action ends the process.
#[test]
fn sigint_from_outside_restores_the_terminal() {
    let mut pty = Pty::start("sigint");
    pty.wait_for("child ready");
    let pid = child_pid(&pty);
    Command::new("kill").args(["-INT", &pid]).status().unwrap();
    let (output, parser) = pty.finish();
    assert!(!output.contains("OUTCOME"), "{output}");
    assert_restored(&output, &parser);
}

/// A handler the application installed before the session runs instead of
/// the default action, after the terminal is given back; and the session's
/// handlers are gone once it ends.
#[test]
fn the_applications_own_handler_runs_after_the_restore() {
    let mut pty = Pty::start("app-handler");
    pty.wait_for("child ready");
    let pid = child_pid(&pty);
    Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    // The process lives on; the terminal is cooked again, so the key
    // arrives with its line.
    pty.wait_for("\x1b[?1049l");
    pty.send("d\r");
    let (output, _) = pty.finish();
    assert!(output.contains("APP HANDLED true"), "{output}");
    assert!(output.contains("HANDLERS BACK true"), "{output}");
}

/// A signal the application ignores (`nohup`'s SIGHUP) stays ignored: the
/// session goes on, and its handlers are put back when it ends.
#[test]
fn an_ignored_sighup_stays_ignored() {
    let mut pty = Pty::start("nohup");
    pty.wait_for("child ready");
    let pid = child_pid(&pty);
    Command::new("kill").args(["-HUP", &pid]).status().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert!(output.contains("HANDLERS BACK true"), "{output}");
    assert_restored(&output, &parser);
}

#[test]
fn restored_after_finishing() {
    let mut pty = Pty::start("done");
    pty.wait_for("child ready");
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert!(output.contains("HANDLERS BACK true"), "{output}");
    assert_restored(&output, &parser);
}

#[test]
fn restored_after_ctrl_c() {
    let mut pty = Pty::start("interrupt");
    pty.wait_for("child ready");
    pty.send("\x03");
    let (output, parser) = pty.finish();
    assert!(output.contains("OUTCOME Ok(Interrupted)"), "{output}");
    assert_restored(&output, &parser);
}

#[test]
fn restored_after_a_panic() {
    let mut pty = Pty::start("panic");
    pty.wait_for("child ready");
    pty.send("p");
    let (output, parser) = pty.finish();
    assert!(output.contains("child panics on purpose"), "{output}");
    assert!(!output.contains("OUTCOME"), "{output}");
    assert_restored(&output, &parser);
}

#[test]
fn restored_for_a_handoff_and_taken_back() {
    let mut pty = Pty::start("handoff");
    pty.wait_for("child ready");
    pty.send("e");
    pty.wait_for("back from handoff Some(0)");
    pty.send("\r");
    let (output, parser) = pty.finish();
    // The command ran on the normal screen, with the session left: its line
    // is between leaving the alternate screen and entering it again.
    let handed = output.find("handed-off").expect("the command ran");
    let left = output[..handed].rfind("\x1b[?1049l").expect("left before");
    let entered = output[handed..].find("\x1b[?1049h").expect("entered after");
    assert!(left < handed && entered > 0);
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert_restored(&output, &parser);
}

#[test]
fn a_session_inside_a_session_is_refused() {
    let mut pty = Pty::start("nested");
    pty.wait_for("child ready");
    pty.send("n");
    // The inner run fails and the outer terminal is still raw.
    pty.wait_for("nested Err(\"ResourceBusy\") raw true");
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert_restored(&output, &parser);
}

/// In a terminal with the kitty keyboard protocol, the session pushes its
/// flags on the alternate screen and pops them before leaving it, on every
/// way out. Keys come in the protocol's encoding.
#[test]
fn the_kitty_protocol_is_popped_on_every_way_out() {
    let mut pty = Pty::start_kitty("kitty-done");
    pty.wait_for("child ready");
    let text = pty.text();
    let pushed = text.find("\x1b[>3u").expect("the flags are pushed");
    assert!(text[..pushed].contains("\x1b[?1049h"), "{text:?}");
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    let popped = output.rfind("\x1b[<1u").expect("the flags are popped");
    assert!(output[popped..].contains("\x1b[?1049l"), "{output:?}");
    assert_restored(&output, &parser);

    // Ctrl+C as the protocol sends it, and a panic.
    for (mode, key, outcome) in [
        ("kitty-interrupt", "\x1b[99;5u", "OUTCOME Ok(Interrupted)"),
        ("kitty-panic", "p", "child panics on purpose"),
    ] {
        let mut pty = Pty::start_kitty(mode);
        pty.wait_for("child ready");
        pty.send(key);
        let (output, parser) = pty.finish();
        assert!(output.contains(outcome), "{mode}: {output}");
        assert!(output.contains("\x1b[<1u"), "{mode}: {output:?}");
        assert_restored(&output, &parser);
    }

    // Given back for a hand-off and taken again.
    let mut pty = Pty::start_kitty("kitty-handoff");
    pty.wait_for("child ready");
    pty.send("e");
    pty.wait_for("back from handoff Some(0)");
    pty.send("\r");
    let (output, parser) = pty.finish();
    let handed = output.find("handed-off").expect("the command ran");
    assert!(output[..handed].contains("\x1b[<1u"), "{output:?}");
    assert!(output[handed..].contains("\x1b[>3u"), "{output:?}");
    assert_restored(&output, &parser);
}

/// With standard output piped, as in `answer=$(rich write)`, the kitty
/// query is not asked: crossterm would write it to standard output, into
/// the answer, and the terminal's reply would reach the shell afterwards.
#[test]
fn a_piped_answer_holds_no_kitty_query() {
    let mut pty = Pty::start_kitty_piped("piped");
    pty.wait_for("child ready");
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))$"),
        "{output}"
    );
    assert!(!output.contains("\\033[?u"), "{output:?}");
    assert!(!output.contains("\x1b[?u"), "{output:?}");
    assert_restored(&output, &parser);
}

#[test]
fn kitty_releases_reach_the_component_and_repeats_press() {
    let mut pty = Pty::start_kitty("kitty-release");
    pty.wait_for("child ready");
    // Ctrl+X let go, then Ctrl+D held down until it repeats: with flags 1
    // and 2 a terminal reports both for keys with Ctrl (plain text keys
    // stay text, with no release).
    pty.send("\x1b[120;5:3u");
    pty.wait_for("released ctrl+x!");
    pty.send("\x1b[100;5:2u");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert_restored(&output, &parser);
}

#[test]
fn ctrl_z_pops_the_kitty_protocol_and_fg_pushes_it_again() {
    let mut pty = Pty::start_kitty("kitty-ctrl-z");
    suspends_and_resumes(&mut pty, |pty, _| pty.send("\x1b[122;5u"));
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    // Pushed at the start and again on `fg`.
    assert_eq!(output.matches("\x1b[>3u").count(), 2, "{output:?}");
    assert_restored(&output, &parser);
}

#[test]
fn ctrl_z_gives_the_terminal_back_and_fg_takes_it_again() {
    let mut pty = Pty::start("ctrl-z");
    suspends_and_resumes(&mut pty, |pty, _| pty.send("\x1a"));
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert_restored(&output, &parser);
}

#[test]
fn sigtstp_from_outside_gives_the_terminal_back_too() {
    let mut pty = Pty::start("sigtstp");
    suspends_and_resumes(&mut pty, |_, pid| {
        Command::new("kill").args(["-TSTP", pid]).status().unwrap();
    });
    pty.send("\r");
    let (output, parser) = pty.finish();
    assert!(
        output.contains("OUTCOME Ok(Done(\"finished\"))"),
        "{output}"
    );
    assert_restored(&output, &parser);
}

/// Enter typed while the process is stopped finishes the component the
/// moment it continues, racing the signal thread's resume: the session
/// must still end restored, not with its modes turned back on after.
#[test]
fn a_session_that_ends_as_it_resumes_stays_restored() {
    for _ in 0..5 {
        let mut pty = Pty::start("resume-race");
        pty.wait_for("child ready");
        let pid = child_pid(&pty);
        Command::new("kill").args(["-TSTP", &pid]).status().unwrap();
        pty.wait_for("\x1b[?1049l");
        pty.send("d");
        std::thread::sleep(std::time::Duration::from_millis(100));
        Command::new("kill").args(["-CONT", &pid]).status().unwrap();
        let (output, parser) = pty.finish();
        assert!(
            output.contains("OUTCOME Ok(Done(\"finished\"))"),
            "{output}"
        );
        assert_restored(&output, &parser);
    }
}
