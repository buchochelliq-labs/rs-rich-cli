//! Children with no controlling terminal: [`ConnectionOptions::detach`]
//! and [`TerminalOptions::detach`].
//!
//! [`ConnectionOptions::detach`]: crate::ConnectionOptions::detach
//! [`TerminalOptions::detach`]: crate::TerminalOptions::detach

use std::process::Command;

/// Starts `command` with no controlling terminal: on Unix in a session of
/// its own (`setsid`), which also makes it the leader of a process group of
/// its own, so opening `/dev/tty` fails (`ENXIO`); on Windows with no
/// console window (`CREATE_NO_WINDOW`), so it cannot write to or read from
/// the user's console. Its standard streams are what `command` says.
pub(crate) fn detach(command: &mut Command) {
    #[cfg(unix)]
    new_session(command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// `CREATE_NO_WINDOW`, from the Windows process creation flags.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = command;
}

#[cfg(unix)]
#[allow(unsafe_code)] // pre_exec is unsafe: the closure only calls setsid.
fn new_session(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid is async-signal-safe, and nothing else runs between
    // fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A detached child cannot open the terminal: whatever it writes there
    /// would pass every sanitizer, and it would read the user's keys.
    #[test]
    fn a_detached_child_has_no_terminal() {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "if (: < /dev/tty) 2>/dev/null; then echo tty; else echo none; fi",
        ]);
        detach(&mut command);
        let out = command.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "none");
    }

    /// It leads a session of its own: its session id is its own pid.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_detached_child_leads_its_own_session() {
        let mut command = Command::new("sh");
        command.args(["-c", "cut -d' ' -f6 /proc/$$/stat; echo $$"]);
        detach(&mut command);
        let out = String::from_utf8(command.output().unwrap().stdout).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], lines[1], "{out}");
    }
}
