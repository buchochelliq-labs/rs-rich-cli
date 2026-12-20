//! Running a tape, and writing or checking what it produced.

use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::keys::{KeyEvent, Press};
use crate::output::{Fonts, Look, VIDEO_TEXT_SIZE, cast, html, png, raster, svg, video};
use crate::pty::{FRAME_RATE, MAX_VIDEO, Session, Timeline};
use crate::snapshot::{Snapshot, Theme};
use crate::sound::{self, Audio};
use crate::tapes::{Format, Mask, Output, Pattern, PatternError, Shell, Step, Tape, Warning};
use crate::text::visible;

/// The prompt the recorded shell shows; `run` waits for it.
const PROMPT: &str = "❯";
/// How long an `Exec` command may run before it is killed and the run
/// fails.
pub const EXEC_TIMEOUT: Duration = Duration::from_secs(60);
/// How much of an `Exec` command's error output is kept for its report.
const EXEC_STDERR: u64 = 64 * 1024;
/// A held key's autorepeat unless the tape sets one (`Set KeyRepeat`): the
/// delay before the first repeat, then the interval between repeats.
pub const KEY_REPEAT: (Duration, Duration) =
    (Duration::from_millis(200), Duration::from_millis(33));
/// The longest a recording run may take, from the shell's start to the
/// last step: one hour. A tape still running then fails
/// ([`RecordError::TooLong`]); every `Sleep`, `Wait` and `Hold` is cut
/// short to end by it.
pub const MAX_RUN: Duration = Duration::from_secs(3600);

/// Whether `stem` may name a recording: its output directory, the prefix of
/// its cast, GIF and MP4, and its workspace. Not empty, `.` or `..`, and no
/// path separators or control characters, so everything written stays
/// inside the output directory.
///
/// ```
/// use rich_record::record::is_valid_stem;
///
/// assert!(is_valid_stem("demo") && is_valid_stem("v1.2"));
/// assert!(!is_valid_stem("..") && !is_valid_stem("a/b"));
/// ```
pub fn is_valid_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem != "."
        && stem != ".."
        && !stem
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

/// Why a tape could not be recorded.
#[derive(Debug)]
#[non_exhaustive]
pub enum RecordError {
    /// A `Wait` saw no match within its timeout.
    Timeout {
        /// The tape line.
        line: usize,
        /// The pattern, as the tape wrote it.
        pattern: String,
        /// The screen's text when it gave up, as the program wrote it.
        screen: String,
    },
    /// A `Wait` pattern failed to match (it needed more backtracking than
    /// [`crate::tape::BACKTRACK_LIMIT`]).
    Pattern {
        /// The tape line.
        line: usize,
        /// Why.
        source: PatternError,
    },
    /// An `Exec` command exited with a failure.
    Exec {
        /// The tape line.
        line: usize,
        /// How it exited.
        status: ExitStatus,
        /// The start of its error output (at most 64 KiB), lossily decoded.
        stderr: String,
    },
    /// An `Exec` command ran longer than [`EXEC_TIMEOUT`] and was killed.
    ExecTimeout {
        /// The tape line.
        line: usize,
    },
    /// The tape's shell could not be started.
    ShellStart {
        /// The shell.
        shell: Shell,
        /// Why.
        source: std::io::Error,
    },
    /// The terminal emulator failed on the program's output.
    Emulator {
        /// The tape line it was found at (0 before the first step).
        line: usize,
        /// What failed.
        message: String,
    },
    /// The tape takes no `Screenshot`.
    NoScreenshot,
    /// The stem cannot name a recording (see [`is_valid_stem`]).
    InvalidName {
        /// The stem.
        stem: String,
    },
    /// A step the tape cannot take: a `KeyUp` of a key not held, a `Write`
    /// that would leave the workspace, a size outside the limits.
    Step {
        /// The tape line.
        line: usize,
        /// What is wrong.
        message: String,
    },
    /// The run passed [`MAX_RUN`].
    TooLong {
        /// The limit.
        limit: Duration,
    },
    /// Reading or writing a file, or talking to the shell, failed.
    Io {
        /// The tape line (0 outside the steps).
        line: usize,
        /// Why.
        source: std::io::Error,
    },
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = |f: &mut fmt::Formatter<'_>, line: usize| {
            if line > 0 {
                write!(f, "line {line}: ")
            } else {
                Ok(())
            }
        };
        match self {
            RecordError::Timeout {
                line,
                pattern,
                screen,
            } => {
                at(f, *line)?;
                write!(
                    f,
                    "timed out waiting for {}; the screen shows:\n{}",
                    visible(pattern),
                    visible(screen)
                )
            }
            RecordError::Pattern { line, source } => {
                at(f, *line)?;
                source.fmt(f)
            }
            RecordError::Exec {
                line,
                status,
                stderr,
            } => {
                at(f, *line)?;
                write!(f, "Exec failed ({status}): {}", visible(stderr))
            }
            RecordError::ExecTimeout { line } => {
                at(f, *line)?;
                write!(f, "Exec timed out after {}s", EXEC_TIMEOUT.as_secs())
            }
            RecordError::ShellStart { shell, source } => {
                write!(f, "cannot start {}: {source}", shell.name())
            }
            RecordError::Emulator { line, message } => {
                at(f, *line)?;
                write!(f, "the terminal emulator failed: {message}")
            }
            RecordError::NoScreenshot => f.write_str("the tape takes no Screenshot"),
            RecordError::InvalidName { stem } => write!(
                f,
                "{:?} cannot name a recording: it must not be empty, . or .., or contain / or \\",
                visible(stem)
            ),
            RecordError::Step { line, message } => {
                at(f, *line)?;
                f.write_str(message)
            }
            RecordError::TooLong { limit } => write!(
                f,
                "the recording ran longer than {}s; shorten the tape",
                limit.as_secs()
            ),
            RecordError::Io { line, source } => {
                at(f, *line)?;
                source.fmt(f)
            }
        }
    }
}

impl std::error::Error for RecordError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RecordError::Pattern { source, .. } => Some(source),
            RecordError::ShellStart { source, .. } | RecordError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// How a tape is run.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Options {
    /// Put first on `PATH`, so the binaries under test win.
    pub bin_dir: Option<PathBuf>,
    /// Exported as `$REPO` to the shell and to `Exec`, so tapes can copy
    /// fixtures from the repository.
    pub repo: Option<PathBuf>,
    /// The palette to draw in.
    pub theme: Theme,
    /// Video frames a second, over the tape's `Set Framerate`.
    pub frame_rate: Option<f64>,
    /// Record the program's sound, as a tape's `Set Audio on` does
    /// (`rich record --audio`): see [`crate::audio`].
    pub audio: bool,
}

impl Options {
    /// Put `dir` first on `PATH`.
    #[must_use]
    pub fn bin_dir(mut self, dir: impl Into<PathBuf>) -> Options {
        self.bin_dir = Some(dir.into());
        self
    }

    /// Export `dir` as `$REPO`.
    #[must_use]
    pub fn repo(mut self, dir: impl Into<PathBuf>) -> Options {
        self.repo = Some(dir.into());
        self
    }

    /// Draw in `theme`.
    #[must_use]
    pub fn theme(mut self, theme: Theme) -> Options {
        self.theme = theme;
        self
    }

    /// Video frames a second, over the tape's.
    #[must_use]
    pub fn frame_rate(mut self, fps: f64) -> Options {
        self.frame_rate = Some(fps);
        self
    }

    /// Record the program's sound.
    #[must_use]
    pub fn audio(mut self, on: bool) -> Options {
        self.audio = on;
        self
    }
}

/// What a tape produced.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Recording {
    /// The tape's name: its output directory's, and the prefix of its
    /// cast, GIF, APNG, MP4 and page.
    pub stem: String,
    /// The tape's title, or its stem.
    pub title: String,
    /// How it is presented: the tape's `Set WindowFrame`, `Set Caption`,
    /// `Set KeyOverlay` and `Set FontSize`, under its title.
    pub look: Look,
    /// The tape's `Output` words: `None` for [`Formats::DEFAULT`], `Some`
    /// of an empty list for text grids only.
    pub outputs: Option<Vec<Output>>,
    /// The terminal's width in columns, at the start.
    pub columns: u16,
    /// The terminal's height in rows, at the start.
    pub rows: u16,
    /// The shell it ran in.
    pub shell: Shell,
    /// Screenshots in the order they were taken.
    pub shots: Vec<(String, Snapshot)>,
    /// The tape's `Mask` rewrites, applied to text grids.
    pub masks: Vec<Mask>,
    /// What happened, and the screens it showed.
    pub timeline: Timeline,
    /// Video frames a second: the tape's `Set Framerate` (or
    /// [`Options::frame_rate`]), else [`FRAME_RATE`].
    pub frame_rate: f64,
    /// The program's sound, on the video's clock, when the tape recorded
    /// it (`Set Audio on`, [`Options::audio`]) and the program played any
    /// while shown.
    pub audio: Option<Audio>,
    /// What the run left out: the tape's [`Tape::warnings`], and sound
    /// streams skipped.
    pub warnings: Vec<Warning>,
}

/// A directory of this process's own under the system's temporary
/// directory, made fresh (never one that was there) and readable by its
/// owner alone; removed on drop.
#[derive(Debug)]
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> std::io::Result<TempDir> {
        let base = std::env::temp_dir();
        let mut last = None;
        for attempt in 0u32..16 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path = base.join(format!(
                "rich-record-{label}-{}-{nanos}-{attempt}",
                std::process::id()
            ));
            // `mut` is used only by the Unix mode below.
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&path) {
                Ok(()) => return Ok(TempDir(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    last = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no temporary directory")))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The shell's workspace: a fresh temporary directory, with its home.
fn workspace(stem: &str) -> std::io::Result<TempDir> {
    let dir = TempDir::new(stem)?;
    let path = &dir.0;
    std::fs::create_dir(path.join(".home"))?;
    std::fs::write(
        path.join(".home/.inputrc"),
        "set enable-bracketed-paste off\n",
    )?;
    // zsh reads only this, through ZDOTDIR, when started with -d.
    std::fs::write(
        path.join(".home/.zshrc"),
        format!(
            "PROMPT=$'%{{\\e[1;35m%}}{PROMPT}%{{\\e[0m%}} '\nRPROMPT=''\n\
                 unsetopt PROMPT_SP BEEP\nunset zle_bracketed_paste\nHISTFILE=/dev/null\n"
        ),
    )?;
    Ok(dir)
}

/// The session's environment: pinned so recordings repeat. Nothing else
/// is inherited, so no token or secret in the caller's environment can
/// reach a recording.
fn environment(workspace: &Path, tape: &Tape, options: &Options) -> Vec<(String, String)> {
    let mut env = pinned_environment(workspace, tape, options);
    if tape.audio || options.audio {
        env.push((
            sound::ENV.into(),
            workspace.join(AUDIO_DIR).display().to_string(),
        ));
    }
    env
}

/// Where in the workspace the program's sound streams are written.
const AUDIO_DIR: &str = ".audio";

/// The environment without the sound contract.
fn pinned_environment(workspace: &Path, tape: &Tape, options: &Options) -> Vec<(String, String)> {
    let home = workspace.join(".home");
    let inherited = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    // The shell runs in the workspace, so a relative directory is resolved
    // against where the recorder was started.
    let mut dirs: Vec<PathBuf> = options
        .bin_dir
        .iter()
        .map(|dir| std::path::absolute(dir).unwrap_or_else(|_| dir.clone()))
        .collect();
    dirs.extend(std::env::split_paths(&inherited));
    let path = std::env::join_paths(dirs).map_or_else(
        |_| inherited.to_string_lossy().into_owned(),
        |p| p.to_string_lossy().into_owned(),
    );
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), path),
        ("HOME".into(), home.display().to_string()),
        (
            "XDG_CONFIG_HOME".into(),
            home.join(".config").display().to_string(),
        ),
        (
            "INPUTRC".into(),
            home.join(".inputrc").display().to_string(),
        ),
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("LANG".into(), "C.UTF-8".into()),
        ("LC_ALL".into(), "C.UTF-8".into()),
        ("TZ".into(), "UTC".into()),
        ("PROMPT_COMMAND".into(), String::new()),
        ("HISTFILE".into(), "/dev/null".into()),
    ];
    match tape.shell {
        Shell::Bash => env.push((
            "PS1".into(),
            format!("\\[\\e[1;35m\\]{PROMPT}\\[\\e[0m\\] "),
        )),
        // POSIX sh has no escapes in PS1: the bytes themselves.
        Shell::Sh => env.push(("PS1".into(), format!("\x1b[1;35m{PROMPT}\x1b[0m "))),
        Shell::Zsh => env.push(("ZDOTDIR".into(), home.display().to_string())),
        Shell::Fish => {}
    }
    if let Some(repo) = &options.repo {
        let repo = std::path::absolute(repo).unwrap_or_else(|_| repo.clone());
        env.push(("REPO".into(), repo.display().to_string()));
    }
    env.extend(tape.env.iter().cloned());
    env
}

/// The command line that starts `shell` interactively, without the user's
/// profile or rc files.
fn shell_command(shell: Shell) -> Vec<String> {
    let args: &[&str] = match shell {
        Shell::Bash => &["--noprofile", "--norc", "-i"],
        // -d skips /etc/zsh*; ZDOTDIR points at the workspace's .zshrc.
        Shell::Zsh => &["-d", "-i"],
        Shell::Fish => &[
            "--no-config",
            "--private",
            "-i",
            "-C",
            "function fish_prompt; set_color -o magenta; echo -n '❯'; \
             set_color normal; echo -n ' '; end; set -g fish_greeting ''; \
             set -g fish_autosuggestion_enabled 0",
        ],
        Shell::Sh => &["-i"],
    };
    std::iter::once(shell.name())
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect()
}

/// The major version of the `bash` on `PATH`, if it runs.
fn bash_major() -> Option<u32> {
    let output = Command::new("bash")
        .args(["-c", "echo ${BASH_VERSINFO[0]}"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// Whether `program` is on `PATH` and runs.
fn runs(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// What a run needs a program for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Purpose {
    /// The tape's shell (`Set Shell`).
    Shell,
    /// `sh -c`, for the tape's `Exec` steps.
    Exec,
    /// FFmpeg, for the MP4 and its sound.
    Mp4,
}

/// Whether a program a run needs is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Availability {
    /// It runs.
    Found,
    /// It is not on `PATH`, or does not run.
    Missing,
    /// bash older than 4 (macOS ships 3.2): it runs, but its line editing
    /// may differ from recordings made with a newer one.
    Old {
        /// Its major version.
        major: u32,
    },
    /// FFmpeg without the H.264 encoder (`libx264`) the MP4 is written with.
    NoEncoder,
}

/// A program a run needs, and whether it is there: what
/// [`requirements`] lists.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Requirement {
    /// Its name, as looked up on `PATH`: `bash`, `zsh`, `fish`, `sh` or
    /// `ffmpeg`.
    pub program: &'static str,
    /// What it is for.
    pub purpose: Purpose,
    /// Whether it is there.
    pub availability: Availability,
}

impl Requirement {
    /// Whether the run can go ahead with it: found, or an old bash. A
    /// missing FFmpeg or encoder only skips the MP4 ([`SkipReason`]).
    pub fn is_met(&self) -> bool {
        matches!(
            self.availability,
            Availability::Found | Availability::Old { .. }
        )
    }
}

impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.purpose {
            Purpose::Shell => "the tape's shell",
            Purpose::Exec => "Exec steps",
            Purpose::Mp4 => "the MP4",
        };
        match self.availability {
            Availability::Found => write!(f, "{} ({what}) was found", self.program),
            Availability::Missing => {
                write!(f, "{} ({what}) was not found on PATH", self.program)
            }
            Availability::Old { major } => write!(
                f,
                "bash {major} is older than 4 (macOS ships 3.2): line editing may differ from \
                 recordings made with a newer bash; install one (for example `brew install \
                 bash`) and put it first on PATH"
            ),
            Availability::NoEncoder => write!(
                f,
                "{} ({what}) has no {} encoder; the MP4 is skipped",
                self.program,
                video::ENCODER
            ),
        }
    }
}

/// The programs a run of `tape`, written with `options`, needs, and
/// whether each is there: the tape's shell, `sh` when it has `Exec` steps,
/// and FFmpeg with `libx264` when an MP4 is written. Nothing is recorded:
/// a caller reports them all before running anything. The recording
/// needs a [`Requirement::is_met`] shell and `sh`; a missing FFmpeg only
/// skips the MP4.
pub fn requirements(tape: &Tape, options: &WriteOptions) -> Vec<Requirement> {
    let mut out = Vec::new();
    let shell = tape.shell;
    let availability = match shell {
        Shell::Bash => match bash_major() {
            Some(major) if major < 4 => Availability::Old { major },
            Some(_) => Availability::Found,
            None => Availability::Missing,
        },
        _ if runs(shell.name(), &["-c", "exit 0"]) => Availability::Found,
        _ => Availability::Missing,
    };
    out.push(Requirement {
        program: shell.name(),
        purpose: Purpose::Shell,
        availability,
    });
    if tape
        .steps
        .iter()
        .any(|(_, step)| matches!(step, Step::Exec(_)))
    {
        out.push(Requirement {
            program: "sh",
            purpose: Purpose::Exec,
            availability: if runs("sh", &["-c", "exit 0"]) {
                Availability::Found
            } else {
                Availability::Missing
            },
        });
    }
    let formats = options.chosen(tape.outputs.as_deref());
    if formats.contains(Format::Mp4) {
        out.push(Requirement {
            program: "ffmpeg",
            purpose: Purpose::Mp4,
            availability: match video::ffmpeg() {
                video::Ffmpeg::Ready => Availability::Found,
                video::Ffmpeg::Missing => Availability::Missing,
                video::Ffmpeg::NoEncoder => Availability::NoEncoder,
            },
        });
    }
    out
}

/// The emulator's failure, if it failed, reported at `line`.
fn failed(session: &Session, line: usize) -> Result<(), RecordError> {
    match session.error() {
        Some(message) => Err(RecordError::Emulator { line, message }),
        None => Ok(()),
    }
}

/// The keys a tape holds down, and their autorepeat.
#[derive(Debug)]
struct Held {
    /// Each held key, in the order pressed; only the last repeats, as a
    /// keyboard's does.
    keys: Vec<Press>,
    /// When the last pressed key next repeats.
    next: Option<Instant>,
    repeat: (Duration, Duration),
}

impl Held {
    fn new(repeat: (Duration, Duration)) -> Held {
        Held {
            keys: Vec::new(),
            next: None,
            repeat,
        }
    }

    /// Send `key`'s `event`, as the program's keyboard flags have it.
    fn send(
        session: &mut Session,
        key: Press,
        event: KeyEvent,
        label: bool,
    ) -> std::io::Result<()> {
        match key.bytes(event, session.keyboard_flags()) {
            Some(bytes) => session.send(&bytes, label.then(|| key.label())),
            None => Ok(()),
        }
    }

    fn press(&mut self, session: &mut Session, key: Press) -> std::io::Result<()> {
        self.keys.retain(|held| *held != key);
        self.keys.push(key);
        self.next = Some(Instant::now() + self.repeat.0);
        Held::send(session, key, KeyEvent::Press, true)
    }

    /// Let `key` go; false when it was not held.
    fn release(&mut self, session: &mut Session, key: Press) -> std::io::Result<bool> {
        let Some(at) = self.keys.iter().position(|held| *held == key) else {
            return Ok(false);
        };
        self.keys.remove(at);
        if at == self.keys.len() {
            // The repeating key went: a keyboard repeats none until the
            // next press.
            self.next = None;
        }
        Held::send(session, key, KeyEvent::Release, false)?;
        Ok(true)
    }

    fn release_all(&mut self, session: &mut Session) -> std::io::Result<()> {
        while let Some(&key) = self.keys.last() {
            self.release(session, key)?;
        }
        Ok(())
    }

    /// Send the repeats that are due, none after `until`: a late wake-up
    /// must not send repeats from after the key was let go.
    fn pump(&mut self, session: &mut Session, until: Instant) -> std::io::Result<()> {
        let (Some(&key), Some(mut next)) = (self.keys.last(), self.next) else {
            return Ok(());
        };
        let now = Instant::now().min(until);
        while next <= now {
            Held::send(session, key, KeyEvent::Repeat, false)?;
            next += self.repeat.1;
        }
        self.next = Some(next);
        Ok(())
    }

    /// Wait `delay`, repeating the held key meanwhile.
    fn pause(&mut self, session: &mut Session, delay: Duration) -> std::io::Result<()> {
        let end = Instant::now() + delay;
        loop {
            self.pump(session, end)?;
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            let until = self.next.map_or(end, |next| next.min(end));
            std::thread::sleep(
                until
                    .saturating_duration_since(now)
                    .max(Duration::from_millis(1)),
            );
        }
    }
}

/// Wait until the screen shows `pattern` (each screen shown since the
/// step before tested once, as it comes), for at most `limit`.
fn wait_for(
    session: &mut Session,
    held: &mut Held,
    pattern: &Pattern,
    limit: Duration,
    line: usize,
    from: Option<u64>,
) -> Result<u64, RecordError> {
    let io = |source| RecordError::Io { line, source };
    let end = Instant::now() + limit;
    // After a `Wait`, from the screen it matched on; else every screen
    // since the last mark.
    let mut last = from.and_then(|matched| matched.checked_sub(1));
    loop {
        for (id, screen) in session.seen_after(last) {
            last = Some(id);
            if pattern
                .is_match(&screen)
                .map_err(|source| RecordError::Pattern { line, source })?
            {
                return Ok(id);
            }
        }
        failed(session, line)?;
        if Instant::now() >= end || !session.alive() {
            break;
        }
        held.pause(session, Duration::from_millis(20)).map_err(io)?;
    }
    failed(session, line)?;
    Err(RecordError::Timeout {
        line,
        pattern: pattern.to_string(),
        screen: session.contents(),
    })
}

/// Run `command` with `sh -c` in `workspace`, for at most `limit`. Its error
/// output is read as it is written, so a chatty command cannot fill the pipe
/// and hang, and the command is killed and reaped when it runs too long.
fn exec(
    command: &str,
    workspace: &Path,
    env: &[(String, String)],
    limit: Duration,
    line: usize,
) -> Result<(), RecordError> {
    let mut child = Command::new("sh")
        .args(["-c", command])
        .current_dir(workspace)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| RecordError::Io { line, source })?;
    let (sender, stderr) = std::sync::mpsc::channel();
    if let Some(pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut kept = Vec::new();
            let _ = (&mut pipe).take(EXEC_STDERR).read_to_end(&mut kept);
            // Drain the rest, so the command never blocks on a full pipe.
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            let _ = sender.send(kept);
        });
    }
    // A command that leaves a background process holding the pipe open does
    // not delay the report for long.
    let stderr = || {
        stderr
            .recv_timeout(Duration::from_millis(500))
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .unwrap_or_default()
    };
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(RecordError::Exec {
                    line,
                    status,
                    stderr: stderr(),
                });
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RecordError::ExecTimeout { line });
            }
            Err(source) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RecordError::Io { line, source });
            }
        }
    }
}

/// Run `tape`, named `stem`, and record it: in its shell on a real PTY,
/// with a pinned environment (only the variables in
/// [`docs/formats/tape.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/tape/), so nothing secret is inherited), in a fresh
/// private workspace that is removed afterwards.
///
/// ```no_run
/// use rich_record::Options;
/// use rich_record::record;
///
/// let tape = rich_record::tape::parse(&std::fs::read_to_string("demo.tape")?)?;
/// let recording = record::record(&tape, "demo", &Options::default())?;
/// for (name, snapshot) in &recording.shots {
///     println!("{name}:\n{}", snapshot.text_grid());
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn record(tape: &Tape, stem: &str, options: &Options) -> Result<Recording, RecordError> {
    if !is_valid_stem(stem) {
        return Err(RecordError::InvalidName {
            stem: stem.to_string(),
        });
    }
    let io = |line: usize| move |source| RecordError::Io { line, source };
    let started = Instant::now();
    let deadline = started + MAX_RUN;
    let workspace = workspace(stem).map_err(io(0))?;
    let with_audio = tape.audio || options.audio;
    if with_audio {
        std::fs::create_dir(workspace.0.join(AUDIO_DIR)).map_err(io(0))?;
    }
    let env = environment(&workspace.0, tape, options);
    let shell = shell_command(tape.shell);
    let mut session = Session::start(
        &shell,
        &workspace.0,
        tape.columns,
        tape.rows,
        &env,
        options.theme.clone(),
    )
    .map_err(|source| RecordError::ShellStart {
        shell: tape.shell,
        source,
    })?;
    let mut typing = Duration::from_millis(40);
    let mut timeout = Duration::from_secs(15);
    let prompt = Pattern::text(PROMPT);
    let mut shots = Vec::new();
    let frame_rate = options.frame_rate.or(tape.frame_rate).unwrap_or(FRAME_RATE);
    session.set_frame_rate(frame_rate);
    session.set_kitty_keyboard(tape.kitty_keyboard);
    let mut held = Held::new(tape.key_repeat.unwrap_or(KEY_REPEAT));
    // What is left of the run, for a pause or wait.
    let left = |wanted: Duration| wanted.min(deadline.saturating_duration_since(Instant::now()));
    // An error once the run is over, checked between steps and between the
    // keys of a repeated one.
    let in_time = || {
        if Instant::now() >= deadline {
            Err(RecordError::TooLong { limit: MAX_RUN })
        } else {
            Ok(())
        }
    };
    // Start hidden, on a cleared screen at the prompt.
    wait_for(&mut session, &mut held, &prompt, left(timeout), 0, None)?;
    session.send("clear\r", None).map_err(io(0))?;
    std::thread::sleep(Duration::from_millis(200));
    wait_for(&mut session, &mut held, &prompt, left(timeout), 0, None)?;
    session.show();
    // The screen the last `Wait` matched on, while only `Wait`s follow it.
    let mut waited: Option<u64> = None;
    for (line, step) in &tape.steps {
        in_time()?;
        let line = *line;
        let io = io(line);
        // A `Wait` matches anything shown since the step before it began, so
        // fast output that scrolls past between polls is not missed; one
        // after another `Wait`, anything since the screen that one matched.
        if !matches!(step, Step::Wait { .. }) {
            session.mark();
            waited = None;
        }
        match step {
            Step::TypingDelay(delay) => typing = *delay,
            Step::Timeout(limit) => timeout = *limit,
            Step::Type(text) => {
                for c in text.chars() {
                    in_time()?;
                    // As typed on a keyboard: a press and, when the program
                    // hears them, a release.
                    let flags = session.keyboard_flags();
                    let key = Press::Char(c);
                    let bytes = match key.bytes(KeyEvent::Press, flags) {
                        Some(press) if !flags.is_empty() && !c.is_control() => {
                            press + &key.bytes(KeyEvent::Release, flags).unwrap_or_default()
                        }
                        _ => c.to_string(),
                    };
                    session.send(&bytes, None).map_err(io)?;
                    held.pause(&mut session, left(typing)).map_err(io)?;
                }
            }
            Step::Paste(text) => {
                in_time()?;
                // As a terminal pastes: marked, when the program asked.
                let bytes = if session.bracketed_paste() {
                    format!("\x1b[200~{text}\x1b[201~")
                } else {
                    text.clone()
                };
                session.send(&bytes, None).map_err(io)?;
                held.pause(&mut session, left(typing)).map_err(io)?;
            }
            Step::Key { key, count } => {
                let key = Press::Key(*key);
                for _ in 0..*count {
                    in_time()?;
                    let flags = session.keyboard_flags();
                    let mut bytes = key.bytes(KeyEvent::Press, flags).unwrap_or_default();
                    bytes += &key.bytes(KeyEvent::Release, flags).unwrap_or_default();
                    session.send(&bytes, Some(key.label())).map_err(io)?;
                    held.pause(&mut session, left(typing.max(Duration::from_millis(120))))
                        .map_err(io)?;
                }
            }
            Step::KeyDown(key) => held.press(&mut session, *key).map_err(io)?,
            Step::KeyUp(key) => {
                if !held.release(&mut session, *key).map_err(io)? {
                    return Err(RecordError::Step {
                        line,
                        message: format!(
                            "KeyUp {}: the key is not held (KeyDown it first)",
                            key.label()
                        ),
                    });
                }
            }
            Step::Hold { key, duration } => {
                held.press(&mut session, *key).map_err(io)?;
                held.pause(&mut session, left(*duration)).map_err(io)?;
                held.release(&mut session, *key).map_err(io)?;
            }
            Step::Mouse(mouse) => {
                for _ in 0..mouse.count {
                    in_time()?;
                    for (i, report) in mouse.reports().iter().enumerate() {
                        let label = (i == 0).then(|| mouse.label());
                        session.send(report, label).map_err(io)?;
                        held.pause(&mut session, left(Duration::from_millis(30)))
                            .map_err(io)?;
                    }
                    held.pause(&mut session, left(typing.max(Duration::from_millis(120))))
                        .map_err(io)?;
                }
            }
            Step::Sleep(delay) => held.pause(&mut session, left(*delay)).map_err(io)?,
            Step::Wait {
                pattern,
                timeout: limit,
            } => {
                // A `Wait` right after another goes on from the screen that
                // one matched on: the two are a sequence, and the second
                // cannot match what was shown before the first did.
                waited = Some(wait_for(
                    &mut session,
                    &mut held,
                    pattern,
                    left(limit.unwrap_or(timeout)),
                    line,
                    waited,
                )?);
            }
            Step::Screenshot(name) => {
                if !crate::tapes::is_valid_screenshot_name(name)
                    || shots.iter().any(|(taken, _)| taken == name)
                {
                    // `parse` checks both; a tape built in code may not.
                    return Err(RecordError::Step {
                        line,
                        message: format!(
                            "screenshot name {:?} must be letters, digits, - or _, and taken once",
                            visible(name)
                        ),
                    });
                }
                // Let a repaint in flight land.
                held.pause(&mut session, left(Duration::from_millis(150)))
                    .map_err(io)?;
                shots.push((name.clone(), session.snapshot()));
            }
            Step::Hide => session.hide(),
            Step::Show => session.show(),
            Step::Resize { columns, rows } => session.resize(*columns, *rows).map_err(io)?,
            Step::Write { path, content } => {
                // `parse` checks this too; a tape built in code may not.
                if !crate::tapes::write_path_allowed(path) {
                    return Err(RecordError::Step {
                        line,
                        message: format!(
                            "Write path {:?} must be relative and stay in the workspace",
                            visible(path)
                        ),
                    });
                }
                let target = workspace.0.join(path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(io)?;
                }
                std::fs::write(target, content).map_err(io)?;
            }
            Step::Exec(command) => exec(command, &workspace.0, &env, EXEC_TIMEOUT, line)?,
        }
        failed(&session, line)?;
    }
    in_time()?;
    held.release_all(&mut session).map_err(io(0))?;
    std::thread::sleep(Duration::from_millis(300));
    failed(&session, 0)?;
    session.hide();
    let spans = session.spans();
    let timeline = session.finish();
    let mut warnings = tape.warnings.clone();
    let audio = if with_audio {
        let zero = timeline.frames.first().map_or(0.0, |(t, _)| *t);
        let (streams, skipped) = sound::read_dir(&workspace.0.join(AUDIO_DIR));
        warnings.extend(skipped);
        match sound::compose(&streams, &spans, zero) {
            Ok(audio) => audio,
            Err(warning) => {
                warnings.push(warning);
                None
            }
        }
    } else {
        None
    };
    if shots.is_empty() {
        return Err(RecordError::NoScreenshot);
    }
    let title = tape.title.clone().unwrap_or_else(|| stem.to_string());
    let mut look = Look::default()
        .title(title.clone())
        .window(tape.window_frame.unwrap_or(true))
        .key_overlay(tape.key_overlay.unwrap_or(true))
        .video_text_size(f32::from(tape.font_size.unwrap_or(VIDEO_TEXT_SIZE)));
    look.caption.clone_from(&tape.caption);
    Ok(Recording {
        stem: stem.to_string(),
        title,
        look,
        outputs: tape.outputs.clone(),
        columns: tape.columns,
        rows: tape.rows,
        shell: tape.shell,
        shots,
        masks: tape.masks.clone(),
        timeline,
        frame_rate,
        audio,
        warnings,
    })
}

impl Recording {
    /// A screenshot's text grid ([`Snapshot::text_grid`]) with the tape's
    /// masks applied: what `write` writes and `check` compares. An error
    /// when a mask needs more backtracking than
    /// [`crate::tape::BACKTRACK_LIMIT`].
    pub fn text_grid(&self, snapshot: &Snapshot) -> Result<String, PatternError> {
        crate::tapes::apply_masks(&self.masks, &snapshot.text_grid())
    }

    /// The formats the tape asks for: its `Output` formats, or
    /// [`Formats::DEFAULT`] (every format but the APNG) when it has none.
    pub fn default_formats(&self) -> Formats {
        tape_formats(self.outputs.as_deref())
    }

    /// The formats to write: the tape's `Output` formats that `requested`
    /// also allows, or `requested` itself when the tape has no `Output`.
    pub fn formats(&self, requested: Formats) -> Formats {
        chosen_formats(self.outputs.as_deref(), Some(requested))
    }

    /// The file a per-tape `format` is written to, relative to the output
    /// directory: the path the tape's `Output` gave, else
    /// `<stem>.<extension>`.
    pub fn output_path(&self, format: Format) -> String {
        self.outputs
            .iter()
            .flatten()
            .rev()
            .filter(|output| output.format == format)
            .find_map(|output| output.path.clone())
            .unwrap_or_else(|| format!("{}.{}", self.stem, format.extension()))
    }
}

/// The formats `outputs` ask for: theirs, or [`Formats::DEFAULT`] when
/// the tape has no `Output`.
fn tape_formats(outputs: Option<&[Output]>) -> Formats {
    match outputs {
        None => Formats::DEFAULT,
        Some(outputs) => outputs.iter().map(|output| output.format).collect(),
    }
}

/// The formats written for `outputs` when the caller asks for `requested`
/// (`None`: the tape's own choice).
fn chosen_formats(outputs: Option<&[Output]>, requested: Option<Formats>) -> Formats {
    match requested {
        None => tape_formats(outputs),
        Some(requested) if outputs.is_none() => requested,
        Some(requested) => tape_formats(outputs).intersect(requested),
    }
}

/// Which files [`write()`] produces: a set of [`Format`]s. Text grids are
/// always written: `--check` needs them.
///
/// ```
/// use rich_record::{Format, Formats};
///
/// let formats = Formats::NONE.with(Format::Png).with(Format::Gif);
/// assert!(formats.contains(Format::Gif) && !formats.contains(Format::Svg));
/// assert_eq!(formats.intersect(Formats::NO_VIDEO), Formats::NONE.with(Format::Png));
/// assert_eq!([Format::Png, Format::Gif].into_iter().collect::<Formats>(), formats);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Formats(u16);

impl Formats {
    const fn bit(format: Format) -> u16 {
        match format {
            Format::Png => 1,
            Format::Svg => 2,
            Format::Cast => 4,
            Format::Gif => 8,
            Format::Apng => 16,
            Format::Mp4 => 32,
            Format::Html => 64,
        }
    }

    /// Text grids only.
    pub const NONE: Formats = Formats(0);
    /// Every format.
    pub const ALL: Formats = Formats(127);
    /// What a tape with no `Output` writes: every format but the APNG,
    /// which is written only when an `Output` or the caller names it.
    pub const DEFAULT: Formats = Formats(127 & !Formats::bit(Format::Apng));
    /// The stills and the cast: everything but video and the page's player
    /// (GIF, APNG, MP4, HTML), as `rich record --no-video` writes.
    pub const NO_VIDEO: Formats =
        Formats(Formats::bit(Format::Png) | Formats::bit(Format::Svg) | Formats::bit(Format::Cast));

    /// Whether `format` is written.
    pub const fn contains(self, format: Format) -> bool {
        self.0 & Formats::bit(format) != 0
    }

    /// These and `format`.
    #[must_use]
    pub const fn with(self, format: Format) -> Formats {
        Formats(self.0 | Formats::bit(format))
    }

    /// These without `format`.
    #[must_use]
    pub const fn without(self, format: Format) -> Formats {
        Formats(self.0 & !Formats::bit(format))
    }

    /// The formats in both.
    #[must_use]
    pub const fn intersect(self, other: Formats) -> Formats {
        Formats(self.0 & other.0)
    }

    /// Whether no format but the text grids is written.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The formats, in [`Format::ALL`]'s order.
    pub fn iter(self) -> impl Iterator<Item = Format> {
        Format::ALL
            .iter()
            .copied()
            .filter(move |format| self.contains(*format))
    }
}

impl FromIterator<Format> for Formats {
    fn from_iter<I: IntoIterator<Item = Format>>(formats: I) -> Formats {
        formats.into_iter().fold(Formats::NONE, Formats::with)
    }
}

/// The screenshots [`write()`] last wrote into `dir`, from the `screenshots`
/// list in its `provenance.json` (any schema; the rest is ignored).
fn manifest(dir: &Path) -> BTreeSet<String> {
    let Ok(text) = std::fs::read_to_string(dir.join("provenance.json")) else {
        return BTreeSet::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeSet::new();
    };
    json.get("screenshots")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        // A name that could leave `dir` is never ours.
        .filter(|name| crate::tapes::is_valid_screenshot_name(name))
        .map(str::to_string)
        .collect()
}

/// Names of committed screenshots the recording no longer takes: those the
/// last [`write()`] listed in `provenance.json` and this recording does not
/// take. Other files in the directory are never counted, or removed, however
/// they are named.
fn orphans(recording: &Recording, dir: &Path) -> Vec<String> {
    let taken: BTreeSet<&str> = recording
        .shots
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    manifest(dir)
        .into_iter()
        .filter(|name| !taken.contains(name.as_str()))
        .collect()
}

/// A difference [`check`] found. Its `Display` makes control and format
/// characters visible (the committed file and the screen are not to be
/// trusted with a terminal); the fields keep the text as it is.
#[derive(Debug)]
#[non_exhaustive]
pub enum Problem {
    /// The screenshot's text differs from `<name>.txt`: a unified diff,
    /// the committed grid against this run's.
    Differs {
        /// The screenshot's name.
        name: String,
        /// The diff.
        diff: String,
    },
    /// `<name>.txt` is not there: the screenshot was never written.
    Missing {
        /// The screenshot's name.
        name: String,
    },
    /// `<name>.txt` could not be read (or is not UTF-8).
    Unreadable {
        /// The screenshot's name.
        name: String,
        /// Why.
        source: std::io::Error,
    },
    /// A `Mask` failed on the screenshot's text.
    Mask {
        /// The screenshot's name.
        name: String,
        /// The mask's tape line.
        line: usize,
        /// Why.
        source: PatternError,
    },
    /// A committed screenshot the tape no longer takes.
    Orphaned {
        /// The screenshot's name.
        name: String,
    },
}

impl Problem {
    /// The screenshot it is about.
    pub fn name(&self) -> &str {
        match self {
            Problem::Differs { name, .. }
            | Problem::Missing { name }
            | Problem::Unreadable { name, .. }
            | Problem::Mask { name, .. }
            | Problem::Orphaned { name } => name,
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Differs { name, diff } => {
                write!(f, "screenshot {name} differs\n{}", visible(diff))
            }
            Problem::Missing { name } => write!(
                f,
                "screenshot {name} has no committed {name}.txt; record the tape to write it"
            ),
            Problem::Unreadable { name, source } => {
                write!(f, "committed {name}.txt cannot be read: {source}")
            }
            Problem::Mask { name, line, source } => {
                write!(
                    f,
                    "screenshot {name}: the Mask at line {line} failed: {source}"
                )
            }
            Problem::Orphaned { name } => write!(
                f,
                "committed screenshot {name} is no longer taken; regenerate to remove it"
            ),
        }
    }
}

impl std::error::Error for Problem {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Problem::Unreadable { source, .. } => Some(source),
            Problem::Mask { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// The line of the mask a pattern error came from.
fn mask_line(masks: &[Mask], error: &PatternError) -> usize {
    let pattern = match error {
        PatternError::BacktrackLimit { pattern }
        | PatternError::Invalid { pattern, .. }
        | PatternError::Replacement { pattern, .. }
        | PatternError::Failed { pattern, .. } => pattern.as_str(),
    };
    masks
        .iter()
        .find(|mask| mask.pattern() == pattern)
        .map_or(0, Mask::line)
}

/// Compare each screenshot's text grid with `dir/<name>.txt`, byte for
/// byte. Only text is compared: not colours, attributes, images, the cast
/// or the images and video written beside it. The grid's format is
/// promised for 1.x (UTF-8, LF line endings, one line a row with trailing
/// spaces trimmed, a final line feed); its content can change in a minor
/// when the emulator is fixed, with a "re-record" note.
pub fn check(recording: &Recording, dir: &Path) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (name, snapshot) in &recording.shots {
        let name = name.clone();
        let got = match recording.text_grid(snapshot) {
            Ok(got) => got,
            Err(source) => {
                let line = mask_line(&recording.masks, &source);
                problems.push(Problem::Mask { name, line, source });
                continue;
            }
        };
        let want = match std::fs::read_to_string(dir.join(format!("{name}.txt"))) {
            Ok(want) => want,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                problems.push(Problem::Missing { name });
                continue;
            }
            Err(source) => {
                problems.push(Problem::Unreadable { name, source });
                continue;
            }
        };
        if got != want {
            let diff =
                rich_ext::diff::engine::TextDiff::new(&want, &got).unified("committed", "this run");
            problems.push(Problem::Differs { name, diff });
        }
    }
    problems.extend(
        orphans(recording, dir)
            .into_iter()
            .map(|name| Problem::Orphaned { name }),
    );
    problems
}

/// FNV-1a, 64-bit: a change detector for the tape in provenance, not an
/// integrity check.
fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// What `provenance.json` says about where a recording came from, as its
/// caller knows it: the library runs no program to find out. The file's
/// schema is in [`docs/formats/provenance.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/provenance/).
///
/// ```
/// use rich_record::Provenance;
///
/// let provenance = Provenance::new("docs/tapes/demo.tape", b"Type x\n".to_vec())
///     .rich("rich 0.3.0")
///     .commit("0123abcd");
/// assert_eq!(provenance.tape, "docs/tapes/demo.tape");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Provenance {
    /// The tape's path, written as given: pass it relative to the
    /// repository, so no home directory reaches a committed file.
    pub tape: String,
    /// The tape's bytes, fingerprinted (FNV-1a, a change detector).
    pub tape_bytes: Vec<u8>,
    /// The `rich` that drove the recording, as `rich --version` prints it.
    pub rich: Option<String>,
    /// The commit the tape was recorded at.
    pub commit: Option<String>,
}

impl Provenance {
    /// Provenance of the tape at `path` (relative to the repository), whose
    /// bytes are `bytes`.
    pub fn new(path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Provenance {
        Provenance {
            tape: path.into(),
            tape_bytes: bytes.into(),
            rich: None,
            commit: None,
        }
    }

    /// The `rich` that drove the recording (`rich --version`'s line).
    #[must_use]
    pub fn rich(mut self, version: impl Into<String>) -> Provenance {
        self.rich = Some(version.into());
        self
    }

    /// The commit the tape was recorded at.
    #[must_use]
    pub fn commit(mut self, commit: impl Into<String>) -> Provenance {
        self.commit = Some(commit.into());
        self
    }
}

/// How [`write()`] writes a recording.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct WriteOptions {
    /// The formats: `None` (the default) for the tape's own choice (its
    /// `Output` formats, else [`Formats::DEFAULT`]); a set is intersected
    /// with the tape's `Output` formats when it has any.
    pub formats: Option<Formats>,
    /// The fonts stills and video are drawn in (default: the embedded
    /// ones).
    pub fonts: Option<Arc<Fonts>>,
    /// The palette.
    pub theme: Theme,
    /// How it is presented, over the recording's own [`Recording::look`].
    pub look: Option<Look>,
    /// What `provenance.json` says; without it none is written, and the
    /// next write cannot tell which screenshots are stale.
    pub provenance: Option<Provenance>,
}

impl WriteOptions {
    /// Write these formats (see [`WriteOptions::formats`]).
    #[must_use]
    pub fn formats(mut self, formats: Formats) -> WriteOptions {
        self.formats = Some(formats);
        self
    }

    /// Draw with `fonts`.
    #[must_use]
    pub fn fonts(mut self, fonts: Fonts) -> WriteOptions {
        self.fonts = Some(Arc::new(fonts));
        self
    }

    /// Draw in `theme`.
    #[must_use]
    pub fn theme(mut self, theme: Theme) -> WriteOptions {
        self.theme = theme;
        self
    }

    /// Present it as `look` rather than as the tape says.
    #[must_use]
    pub fn look(mut self, look: Look) -> WriteOptions {
        self.look = Some(look);
        self
    }

    /// Write `provenance.json`.
    #[must_use]
    pub fn provenance(mut self, provenance: Provenance) -> WriteOptions {
        self.provenance = Some(provenance);
        self
    }

    /// The formats written for a tape with these `outputs`.
    fn chosen(&self, outputs: Option<&[Output]>) -> Formats {
        chosen_formats(outputs, self.formats)
    }
}

/// What [`write()`] produced.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Written {
    /// The formats chosen: the tape's `Output` formats that the caller also
    /// allowed (see [`WriteOptions::formats`]).
    pub formats: Formats,
    /// The files written.
    pub paths: Vec<PathBuf>,
    /// Files those formats called for that could not be made.
    pub skipped: Vec<Skipped>,
}

impl Written {
    /// Whether every file the chosen formats called for was written.
    pub fn is_complete(&self) -> bool {
        self.skipped.is_empty()
    }
}

/// Why [`write()`] could not make a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SkipReason {
    /// FFmpeg is not on `PATH`.
    FfmpegMissing,
    /// FFmpeg has no `libx264`, the H.264 encoder the MP4 is written with.
    EncoderMissing,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkipReason::FfmpegMissing => f.write_str("ffmpeg not found"),
            SkipReason::EncoderMissing => write!(f, "ffmpeg has no {} encoder", video::ENCODER),
        }
    }
}

/// A file [`write()`] could not make, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Skipped {
    /// Its format.
    pub format: Format,
    /// Where it would have been written.
    pub path: PathBuf,
    /// Why it was not.
    pub reason: SkipReason,
}

/// Why [`write()`] wrote nothing, or stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum WriteError {
    /// The recording is too long for what was asked: video (GIF, APNG,
    /// MP4, the page's player) past [`MAX_VIDEO`], or a cast past
    /// [`crate::session::MAX_CAST_BYTES`].
    TooLong {
        /// The format refused.
        format: Format,
    },
    /// An image would be larger than [`crate::render::MAX_PIXELS`].
    TooLarge {
        /// Its width, in pixels.
        width: usize,
        /// Its height, in pixels.
        height: usize,
    },
    /// The recording's stem cannot name its files (see [`is_valid_stem`]).
    InvalidName {
        /// The stem.
        stem: String,
    },
    /// A `Mask` failed on a screenshot's text.
    Mask {
        /// The mask's tape line.
        line: usize,
        /// Why.
        source: PatternError,
    },
    /// Writing a file, or FFmpeg, failed.
    Io {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::TooLong {
                format: Format::Cast,
            } => write!(
                f,
                "the recording's output passes {} bytes, too much for a cast; record it without \
                 the cast, or shorten the tape",
                crate::pty::MAX_CAST_BYTES
            ),
            WriteError::TooLong { .. } => write!(
                f,
                "the recording is longer than {}s, too long for video; record it without GIF, \
                 APNG, MP4 or the HTML player (--no-video), or shorten the tape",
                MAX_VIDEO.as_secs()
            ),
            WriteError::TooLarge { width, height } => write!(
                f,
                "an image would be {width}x{height} pixels, more than {} million; use a smaller \
                 Size or font",
                raster::MAX_PIXELS / 1_000_000
            ),
            WriteError::InvalidName { stem } => write!(
                f,
                "{:?} cannot name a recording: it must not be empty, . or .., or contain / or \\",
                visible(stem)
            ),
            WriteError::Mask { line, source } => {
                write!(f, "the Mask at line {line} failed: {source}")
            }
            WriteError::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WriteError::Mask { source, .. } => Some(source),
            WriteError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// An error unless an image of `columns` x `rows` cells, drawn as `frame`
/// says, fits in [`raster::MAX_PIXELS`].
fn check_pixels(
    columns: usize,
    rows: usize,
    fonts: &Fonts,
    frame: &raster::Frame<'_>,
) -> Result<(), WriteError> {
    let (width, height) = raster::size(columns, rows, fonts, frame);
    if width.saturating_mul(height) > raster::MAX_PIXELS {
        return Err(WriteError::TooLarge { width, height });
    }
    Ok(())
}

/// Where the WAV of a recording's sound goes, relative to the output
/// directory: beside the first of its GIF, APNG, page and cast written
/// (`demo.gif` gives `demo.wav`), or, with none of them, beside an MP4
/// that could not be made. `None` when only an MP4 (which carries the
/// sound) or only stills are written.
fn wav_path(recording: &Recording, formats: Formats, mp4_written: bool) -> Option<String> {
    let beside = [
        (formats.contains(Format::Gif), Format::Gif),
        (formats.contains(Format::Apng), Format::Apng),
        (formats.contains(Format::Html), Format::Html),
        (formats.contains(Format::Cast), Format::Cast),
        (formats.contains(Format::Mp4) && !mp4_written, Format::Mp4),
    ]
    .into_iter()
    .find_map(|(on, format)| on.then_some(format))?;
    let path = recording.output_path(beside);
    let path = Path::new(&path).with_extension("wav");
    Some(path.to_string_lossy().into_owned())
}

/// Write the recording's files into `dir`: per screenshot a text grid (and
/// a PNG and SVG when asked), and the cast, GIF, APNG, MP4 and page the
/// chosen formats call for, at `<stem>.<extension>` or the tape's `Output`
/// path. Screenshots the last write listed in `provenance.json` and this
/// recording no longer takes are removed; with
/// [`WriteOptions::provenance`], the new `provenance.json` lists the
/// screenshots for the next write.
///
/// An MP4 needs FFmpeg with `libx264`. Without them nothing fails: the MP4
/// is listed in [`Written::skipped`] (with the sound, if any, written as a
/// WAV in its place), so a caller that needs the video checks
/// [`Written::is_complete`].
///
/// Refused before anything is written: a stem [`is_valid_stem`] refuses,
/// video of a recording longer than [`MAX_VIDEO`], a cast past
/// [`crate::session::MAX_CAST_BYTES`], and images too large to draw.
///
/// ```no_run
/// use rich_record::Options;
/// use rich_record::record;
/// use rich_record::{Provenance, WriteOptions};
///
/// let source = std::fs::read("docs/tapes/demo.tape")?;
/// let tape = rich_record::tape::parse(&String::from_utf8_lossy(&source))?;
/// let recording = record::record(&tape, "demo", &Options::default())?;
/// let options = WriteOptions::default()
///     .provenance(Provenance::new("docs/tapes/demo.tape", source.clone()));
/// let written = record::write(&recording, "media/demo".as_ref(), &options)?;
/// for skipped in &written.skipped {
///     eprintln!("skipped {}: {}", skipped.path.display(), skipped.reason);
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn write(
    recording: &Recording,
    dir: &Path,
    options: &WriteOptions,
) -> Result<Written, WriteError> {
    let stem = &recording.stem;
    if !is_valid_stem(stem) {
        return Err(WriteError::InvalidName { stem: stem.clone() });
    }
    let formats = options.chosen(recording.outputs.as_deref());
    let embedded;
    let fonts: &Fonts = match &options.fonts {
        Some(fonts) => fonts,
        None => {
            embedded = Fonts::embedded();
            &embedded
        }
    };
    let theme = &options.theme;
    let look = options.look.as_ref().unwrap_or(&recording.look);
    // Without FFmpeg (or its encoder) no MP4 is encoded, so none is
    // validated either: a recording too long or too large for video still
    // writes the rest and reports the MP4 skipped.
    let skip_reason = match formats.contains(Format::Mp4).then(video::ffmpeg) {
        Some(video::Ffmpeg::Missing) => Some(SkipReason::FfmpegMissing),
        Some(video::Ffmpeg::NoEncoder) => Some(SkipReason::EncoderMissing),
        _ => None,
    };
    let encode = match skip_reason {
        Some(_) => formats.without(Format::Mp4),
        None => formats,
    };
    // The HTML page's player plays the same timeline, so it would stop at the
    // cut as silently as a video would.
    let video_formats = [Format::Gif, Format::Apng, Format::Mp4, Format::Html];
    if recording.timeline.truncated
        && let Some(format) = video_formats.into_iter().find(|f| encode.contains(*f))
    {
        return Err(WriteError::TooLong { format });
    }
    if recording.timeline.cast_truncated && encode.contains(Format::Cast) {
        return Err(WriteError::TooLong {
            format: Format::Cast,
        });
    }
    let still = look.still();
    if encode.contains(Format::Png) {
        for (_, snapshot) in &recording.shots {
            check_pixels(snapshot.columns(), snapshot.rows.len(), fonts, &still)?;
        }
    }
    let video = video_formats.into_iter().any(|f| encode.contains(f));
    let samples = if video {
        video::sample_with(&recording.timeline, recording.frame_rate, look.key_overlay)
    } else {
        Vec::new()
    };
    let (video_width, video_height) = video::size(&recording.timeline, &samples, fonts, look);
    if video_width.saturating_mul(video_height) > raster::MAX_PIXELS {
        return Err(WriteError::TooLarge {
            width: video_width,
            height: video_height,
        });
    }
    // Every text grid before anything is written: a failing mask writes
    // nothing.
    let mut grids = Vec::with_capacity(recording.shots.len());
    for (name, snapshot) in &recording.shots {
        let grid = recording
            .text_grid(snapshot)
            .map_err(|source| WriteError::Mask {
                line: mask_line(&recording.masks, &source),
                source,
            })?;
        grids.push((name, snapshot, grid));
    }
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| WriteError::Io { path, source }
    };
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    for name in orphans(recording, dir) {
        for suffix in ["txt", "png", "svg"] {
            let _ = std::fs::remove_file(dir.join(format!("{name}.{suffix}")));
        }
    }
    let mut written = Vec::new();
    let save = |written: &mut Vec<PathBuf>, name: String, bytes: &[u8]| {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        std::fs::write(&path, bytes).map_err(io(&path))?;
        written.push(path);
        Ok::<(), WriteError>(())
    };
    for (name, snapshot, grid) in grids {
        save(&mut written, format!("{name}.txt"), grid.as_bytes())?;
        if encode.contains(Format::Svg) {
            save(
                &mut written,
                format!("{name}.svg"),
                svg::svg(snapshot, theme, look).as_bytes(),
            )?;
        }
        if encode.contains(Format::Png) {
            let canvas =
                png::snapshot_canvas(snapshot, theme, fonts, look).map_err(
                    |error| match error {
                        png::PngError::TooLarge { width, height } => {
                            WriteError::TooLarge { width, height }
                        }
                        other => WriteError::Io {
                            path: dir.join(format!("{name}.png")),
                            source: std::io::Error::new(std::io::ErrorKind::InvalidInput, other),
                        },
                    },
                )?;
            save(&mut written, format!("{name}.png"), &canvas.png())?;
        }
    }
    if encode.contains(Format::Cast) {
        let cast = cast::cast(
            &recording.timeline,
            recording.columns,
            recording.rows,
            &recording.title,
            theme,
            recording.shell,
        );
        save(
            &mut written,
            recording.output_path(Format::Cast),
            cast.as_bytes(),
        )?;
    }
    if encode.contains(Format::Html) {
        let page = html::page(
            look,
            &recording.shots,
            &recording.timeline,
            theme,
            look.key_overlay,
        );
        save(
            &mut written,
            recording.output_path(Format::Html),
            page.as_bytes(),
        )?;
    }
    let mp4_path = dir.join(recording.output_path(Format::Mp4));
    let encode_mp4 = encode.contains(Format::Mp4);
    if encode_mp4 && let Some(parent) = mp4_path.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    // The MP4's sound track, from a WAV FFmpeg reads beside the frames, in
    // a private temporary directory of its own.
    let sound = match &recording.audio {
        Some(audio) if encode_mp4 => {
            let temp = TempDir::new(&format!("{stem}-sound")).map_err(io(&std::env::temp_dir()))?;
            let wav = temp.0.join("sound.wav");
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&wav)
                .and_then(|mut file| std::io::Write::write_all(&mut file, &audio.wav(false)))
                .map_err(io(&wav))?;
            Some((temp, wav, audio.offset))
        }
        _ => None,
    };
    let mut mp4 = if encode_mp4 {
        Some(
            video::Mp4::start(
                &mp4_path,
                video_width,
                video_height,
                recording.frame_rate,
                sound
                    .as_ref()
                    .map(|(_, wav, offset)| (wav.as_path(), *offset)),
            )
            .map_err(io(&mp4_path))?,
        )
    } else {
        None
    };
    let apng_path = dir.join(recording.output_path(Format::Apng));
    let mut apng = if encode.contains(Format::Apng) && !samples.is_empty() {
        if let Some(parent) = apng_path.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let file = std::fs::File::create(&apng_path).map_err(io(&apng_path))?;
        Some(
            raster::Apng::start(
                std::io::BufWriter::new(file),
                video_width,
                video_height,
                samples.len(),
            )
            .map_err(io(&apng_path))?,
        )
    } else {
        None
    };
    let timeline = &recording.timeline;
    let encode_others = mp4.is_some() || apng.is_some();
    // Each frame drawn once for the MP4 and the APNG (the GIF's first pass,
    // when there is a GIF).
    let mut others = |canvas: &raster::Canvas, seconds: f64| -> std::io::Result<()> {
        if let Some(mp4) = mp4.as_mut() {
            mp4.write(canvas, seconds)?;
        }
        if let Some(apng) = apng.as_mut() {
            apng.write(canvas, seconds)?;
        }
        Ok(())
    };
    if encode.contains(Format::Gif) {
        let gif_path = dir.join(recording.output_path(Format::Gif));
        if let Some(parent) = gif_path.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let file = std::fs::File::create(&gif_path).map_err(io(&gif_path))?;
        let mut file = std::io::BufWriter::new(file);
        // The GIF draws every frame twice; the others take them on the first.
        let mut pass = 0;
        raster::gif_streamed(
            video_width,
            video_height,
            |sink| {
                pass += 1;
                video::render_each(timeline, &samples, theme, fonts, look, &mut |canvas, s| {
                    if pass == 1 {
                        others(&canvas, s)?;
                    }
                    sink(canvas, s)
                })
            },
            &mut file,
        )
        .and_then(|()| std::io::Write::flush(&mut file))
        .map_err(io(&gif_path))?;
        written.push(gif_path);
    } else if encode_others {
        video::render_each(timeline, &samples, theme, fonts, look, &mut |canvas, s| {
            others(&canvas, s)
        })
        .map_err(io(&mp4_path))?;
    }
    let mp4_written = mp4.is_some();
    if let Some(mp4) = mp4 {
        mp4.finish().map_err(io(&mp4_path))?;
    }
    drop(sound);
    // The other outputs have no sound of their own: a WAV beside them (or
    // in an MP4's place, when it could not be made).
    if let Some(audio) = &recording.audio
        && let Some(path) = wav_path(recording, formats, mp4_written)
    {
        save(&mut written, path, &audio.wav(true))?;
    }
    if let Some(apng) = apng {
        apng.finish().map_err(io(&apng_path))?;
        written.push(apng_path);
    }
    if let Some(provenance) = &options.provenance {
        let screenshots: Vec<&str> = recording
            .shots
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        let json = json!({
            "schema": 1,
            "tape": provenance.tape,
            "tape_fnv1a64": fingerprint(&provenance.tape_bytes),
            "recorder": format!("rs-rich-record {}", env!("CARGO_PKG_VERSION")),
            "rich": provenance.rich,
            "commit": provenance.commit,
            "screenshots": screenshots,
            "note": "Every frame is real output of the program under test on a PTY.",
        });
        save(
            &mut written,
            "provenance.json".into(),
            format!("{json:#}\n").as_bytes(),
        )?;
    }
    if mp4_written {
        written.push(mp4_path);
    }
    let mut skipped = Vec::new();
    if let Some(reason) = skip_reason {
        skipped.push(Skipped {
            format: Format::Mp4,
            path: dir.join(recording.output_path(Format::Mp4)),
            reason,
        });
    }
    Ok(Written {
        formats,
        paths: written,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording() -> Recording {
        let snapshot = crate::snapshot::test_snapshot(b"hi", 3, 10);
        Recording {
            stem: "s".into(),
            title: "t".into(),
            look: Look::default().title("t"),
            outputs: None,
            columns: 10,
            rows: 3,
            shell: Shell::Bash,
            shots: vec![("shot".into(), snapshot.clone())],
            masks: Vec::new(),
            frame_rate: FRAME_RATE,
            timeline: Timeline {
                frames: vec![(0.0, crate::snapshot::Packed::from(&snapshot))],
                ..Timeline::default()
            },
            audio: None,
            warnings: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rich-record-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn only(formats: &[Format]) -> WriteOptions {
        WriteOptions::default().formats(formats.iter().copied().collect())
    }

    #[test]
    fn stems_cannot_leave_the_output_directory() {
        for stem in ["", ".", "..", "a/b", "a\\b", "../x", "x\u{0}"] {
            assert!(!is_valid_stem(stem), "{stem:?}");
        }
        for stem in ["demo", "my demo", ".hidden", "a..b", "v1.2"] {
            assert!(is_valid_stem(stem), "{stem:?}");
        }
        let dir = scratch("stem");
        let mut recording = recording();
        recording.stem = "..".into();
        let error = write(&recording, &dir, &only(&[])).unwrap_err();
        assert!(matches!(error, WriteError::InvalidName { .. }), "{error}");
        // Refused before anything was written.
        assert!(!dir.exists());
        let tape = crate::tapes::parse("Screenshot x").unwrap();
        let error = record(&tape, "a/b", &Options::default()).unwrap_err();
        assert!(matches!(error, RecordError::InvalidName { .. }), "{error}");
        assert!(
            error.to_string().contains("cannot name a recording"),
            "{error}"
        );
    }

    #[test]
    fn a_recording_too_long_for_video_says_so() {
        let mut recording = recording();
        recording.timeline.truncated = true;
        let dir = scratch("long");
        let error = write(&recording, &dir, &only(&[Format::Gif])).unwrap_err();
        assert!(error.to_string().contains("too long for video"), "{error}");
        assert!(!dir.exists());
        // The HTML player plays the same cut timeline: refused too.
        let error = write(&recording, &dir, &only(&[Format::Html])).unwrap_err();
        assert!(
            matches!(
                error,
                WriteError::TooLong {
                    format: Format::Html
                }
            ),
            "{error}"
        );
        assert!(!dir.exists());
        // Without video it is written.
        write(&recording, &dir, &only(&[])).unwrap();
        assert!(dir.join("shot.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cast_past_its_bound_is_refused() {
        let mut recording = recording();
        recording.timeline.cast_truncated = true;
        let dir = scratch("cast-long");
        let error = write(&recording, &dir, &only(&[Format::Cast])).unwrap_err();
        assert!(
            matches!(
                error,
                WriteError::TooLong {
                    format: Format::Cast
                }
            ),
            "{error}"
        );
        assert!(!dir.exists());
        write(&recording, &dir, &only(&[Format::Png])).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gif_is_written_by_streaming() {
        let dir = scratch("gif");
        let written = write(&recording(), &dir, &only(&[Format::Gif])).unwrap();
        assert!(
            written.paths.iter().any(|p| p.ends_with("s.gif")),
            "{written:?}"
        );
        let bytes = std::fs::read(dir.join("s.gif")).unwrap();
        assert!(bytes.starts_with(b"GIF89a"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cast_names_the_shell_it_ran_in() {
        let mut recording = recording();
        recording.shell = Shell::Zsh;
        let dir = scratch("cast-shell");
        write(&recording, &dir, &only(&[Format::Cast])).unwrap();
        let cast = std::fs::read_to_string(dir.join("s.cast")).unwrap();
        let header: serde_json::Value = serde_json::from_str(cast.lines().next().unwrap()).unwrap();
        assert_eq!(header["env"]["SHELL"], "zsh");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outputs_choose_formats_and_files() {
        let mut recording = recording();
        assert_eq!(recording.formats(Formats::ALL), Formats::ALL);
        assert_eq!(recording.default_formats(), Formats::DEFAULT);
        recording.outputs = crate::tapes::parse("Output gif html\nOutput pages/t.html\n")
            .unwrap()
            .outputs;
        let chosen = recording.formats(Formats::ALL);
        assert_eq!(
            chosen,
            [Format::Gif, Format::Html].into_iter().collect::<Formats>()
        );
        // A run that skips video still skips it.
        assert!(recording.formats(Formats::NO_VIDEO).is_empty());
        assert_eq!(recording.output_path(Format::Html), "pages/t.html");
        assert_eq!(recording.output_path(Format::Gif), "s.gif");
        let dir = scratch("outputs");
        let written = write(&recording, &dir, &only(&[Format::Html])).unwrap();
        assert!(dir.join("pages/t.html").exists(), "{written:?}");
        assert!(dir.join("shot.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_video_drops_the_page_too() {
        for format in [Format::Gif, Format::Apng, Format::Mp4, Format::Html] {
            assert!(!Formats::NO_VIDEO.contains(format), "{format:?}");
        }
        for format in [Format::Png, Format::Svg, Format::Cast] {
            assert!(Formats::NO_VIDEO.contains(format), "{format:?}");
        }
    }

    #[test]
    fn without_ffmpeg_a_long_recording_reports_the_video_skipped() {
        let mut recording = recording();
        recording.timeline.truncated = true;
        recording.outputs = crate::tapes::parse("Output mp4\n").unwrap().outputs;
        let dir = scratch("selected-long");
        let result = write(&recording, &dir, &WriteOptions::default());
        if video::ffmpeg() == video::Ffmpeg::Ready {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("too long for video"), "{error}");
        } else {
            let written = result.unwrap();
            assert!(written.formats.contains(Format::Mp4), "{written:?}");
            assert_eq!(written.skipped.len(), 1, "{written:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_apng_is_written_only_when_asked() {
        let mut recording = recording();
        // No `Output`: every format but the APNG.
        assert_eq!(recording.default_formats(), Formats::DEFAULT);
        const {
            assert!(!Formats::DEFAULT.contains(Format::Apng));
            assert!(Formats::DEFAULT.contains(Format::Gif));
            assert!(Formats::ALL.contains(Format::Apng));
        }
        let video: Formats = [Format::Gif, Format::Apng].into_iter().collect();
        let run = |recording: &Recording, options: &WriteOptions, name: &str| {
            let dir = scratch(name);
            let written = write(recording, &dir, options).unwrap();
            let apng = dir.join("s.apng").exists();
            assert_eq!(apng, written.formats.contains(Format::Apng), "{written:?}");
            assert!(dir.join("s.gif").exists() || !written.formats.contains(Format::Gif));
            let _ = std::fs::remove_dir_all(&dir);
            (written.formats, apng)
        };
        // The default: a GIF and no APNG.
        let options = WriteOptions::default().formats(Formats::DEFAULT.intersect(video));
        let (formats, apng) = run(&recording, &options, "apng-default");
        assert!(formats.contains(Format::Gif) && !apng);
        // `--format apng` (or `all`): asked for, so written.
        let (_, apng) = run(
            &recording,
            &WriteOptions::default().formats(video),
            "apng-format",
        );
        assert!(apng);
        // `Output apng` asks for it too.
        recording.outputs = crate::tapes::parse("Output apng\n").unwrap().outputs;
        let (formats, apng) = run(&recording, &WriteOptions::default(), "apng-output");
        assert!(apng && !formats.contains(Format::Gif) && !formats.contains(Format::Png));
    }

    #[test]
    fn write_honours_the_tape_and_reports_a_skipped_video() {
        let mut recording = recording();
        recording.outputs = crate::tapes::parse("Output png\n").unwrap().outputs;
        let dir = scratch("selected");
        let all = WriteOptions::default().formats(Formats::ALL);
        let written = write(&recording, &dir, &all).unwrap();
        // The tape names a PNG, so ALL does not add the other formats.
        assert_eq!(written.formats, Formats::NONE.with(Format::Png));
        assert!(dir.join("shot.png").exists() && !dir.join("shot.svg").exists());
        assert!(!dir.join("s.cast").exists());
        assert!(written.is_complete(), "{written:?}");
        let _ = std::fs::remove_dir_all(&dir);

        recording.outputs = crate::tapes::parse("Output mp4\n").unwrap().outputs;
        let dir = scratch("selected-mp4");
        let written = write(&recording, &dir, &all).unwrap();
        let mp4 = dir.join("s.mp4");
        match video::ffmpeg() {
            video::Ffmpeg::Ready => assert!(
                written.is_complete() && written.paths.contains(&mp4),
                "{written:?}"
            ),
            other => {
                let reason = if other == video::Ffmpeg::Missing {
                    SkipReason::FfmpegMissing
                } else {
                    SkipReason::EncoderMissing
                };
                assert_eq!(
                    written.skipped,
                    [Skipped {
                        format: Format::Mp4,
                        path: mp4.clone(),
                        reason,
                    }]
                );
                assert!(!written.is_complete() && !mp4.exists());
            }
        }
        // Allowing no video drops the MP4 rather than reporting it skipped.
        let written = write(
            &recording,
            &dir,
            &WriteOptions::default().formats(Formats::NO_VIDEO),
        )
        .unwrap();
        assert!(!written.formats.contains(Format::Mp4) && written.is_complete());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_look_reaches_the_stills() {
        let mut recording = recording();
        let dir = scratch("look");
        let stills = only(&[Format::Png, Format::Svg]);
        write(&recording, &dir, &stills).unwrap();
        let framed = std::fs::read(dir.join("shot.png")).unwrap();
        let svg = std::fs::read_to_string(dir.join("shot.svg")).unwrap();
        assert!(svg.contains("#ff5f57"));
        recording.look = Look::default()
            .title("t")
            .window(false)
            .caption("A caption")
            .key_overlay(false);
        write(&recording, &dir, &stills).unwrap();
        let bare = std::fs::read(dir.join("shot.png")).unwrap();
        let svg = std::fs::read_to_string(dir.join("shot.svg")).unwrap();
        assert!(!svg.contains("#ff5f57") && svg.contains("A&#160;caption"));
        assert_ne!(framed, bare);
        // A look passed in wins over the recording's.
        write(
            &recording,
            &dir,
            &stills.clone().look(Look::default().title("t")),
        )
        .unwrap();
        assert_eq!(std::fs::read(dir.join("shot.png")).unwrap(), framed);
        // The text grid does not change with the presentation.
        assert_eq!(
            std::fs::read_to_string(dir.join("shot.txt")).unwrap(),
            "hi\n\n\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn provenance_is_what_the_caller_passes() {
        let recording = recording();
        let dir = scratch("provenance");
        let provenance = Provenance::new("docs/tapes/s.tape", b"Screenshot shot\n".to_vec())
            .rich("rich 9.9.9")
            .commit("abc123");
        write(&recording, &dir, &only(&[]).provenance(provenance)).unwrap();
        let text = std::fs::read_to_string(dir.join("provenance.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["schema"], 1);
        assert_eq!(json["tape"], "docs/tapes/s.tape");
        assert_eq!(json["tape_fnv1a64"], fingerprint(b"Screenshot shot\n"));
        assert_eq!(json["rich"], "rich 9.9.9");
        assert_eq!(json["commit"], "abc123");
        assert_eq!(json["screenshots"], serde_json::json!(["shot"]));
        // Without a tool or commit, both are null.
        write(
            &recording,
            &dir,
            &only(&[]).provenance(Provenance::new("s.tape", Vec::new())),
        )
        .unwrap();
        let text = std::fs::read_to_string(dir.join("provenance.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(json["rich"].is_null() && json["commit"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `provenance.json` as [`docs/formats/provenance.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/provenance/) writes it down:
    /// schema 1 is written byte for byte as the golden file (but for the
    /// recorder's own version), and the `screenshots` of every schema, the
    /// one before `schema` too, are read back, names that would leave the
    /// directory dropped and unknown keys ignored.
    #[test]
    fn provenance_follows_its_golden_files() {
        let golden = |name: &str| {
            std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/formats/provenance")
                    .join(name),
            )
            .unwrap()
        };
        let recording = recording();
        let dir = scratch("provenance-golden");
        let provenance = Provenance::new("docs/tapes/s.tape", b"Screenshot shot\n".to_vec())
            .rich("rich (rs-rich-cli) 0.0.0")
            .commit("0123456789abcdef0123456789abcdef01234567");
        write(&recording, &dir, &only(&[]).provenance(provenance)).unwrap();
        let written = std::fs::read_to_string(dir.join("provenance.json")).unwrap();
        let ours = format!("\"rs-rich-record {}\"", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            written.replace(&ours, "\"rs-rich-record 0.1.0\""),
            golden("schema-1.json")
        );
        for (file, want) in [
            ("schema-1.json", vec!["shot"]),
            ("before-schema.json", vec!["linear", "text-mode"]),
            ("later-schema.json", vec!["other", "shot"]),
        ] {
            std::fs::write(dir.join("provenance.json"), golden(file)).unwrap();
            assert_eq!(
                manifest(&dir).into_iter().collect::<Vec<_>>(),
                want,
                "{file}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_names_missing_and_unreadable_grids() {
        let recording = recording();
        let dir = scratch("check-missing");
        std::fs::create_dir_all(&dir).unwrap();
        let problems = check(&recording, &dir);
        assert!(
            matches!(&problems[..], [Problem::Missing { name }] if name == "shot"),
            "{problems:?}"
        );
        std::fs::write(dir.join("shot.txt"), [0xff, 0xfe]).unwrap();
        let problems = check(&recording, &dir);
        assert!(
            matches!(&problems[..], [Problem::Unreadable { name, .. }] if name == "shot"),
            "{problems:?}"
        );
        assert!(std::error::Error::source(&problems[0]).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_diff_shows_controls_visibly() {
        let recording = recording();
        let dir = scratch("check-controls");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("shot.txt"), "\x1b]0;x\x07h\u{202e}i\n").unwrap();
        let problems = check(&recording, &dir);
        let Problem::Differs { diff, .. } = &problems[0] else {
            panic!("{problems:?}");
        };
        // The typed diff is raw; its display is not.
        assert!(diff.contains('\x1b'));
        let shown = problems[0].to_string();
        assert!(
            !shown.contains('\x1b') && !shown.contains('\u{202e}'),
            "{shown}"
        );
        assert!(
            shown.contains("\\u{202E}") && shown.contains('␛'),
            "{shown}"
        );
        let error = RecordError::Timeout {
            line: 3,
            pattern: "\"x\"".into(),
            screen: "\x1b[2Jsee \u{9b}".into(),
        };
        let shown = error.to_string();
        assert!(
            shown.starts_with("line 3: timed out") && !shown.contains('\x1b'),
            "{shown}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failing_mask_is_an_error_naming_its_line() {
        let mut recording = recording();
        recording.shots[0].1 = crate::snapshot::test_snapshot(&[b'a'; 40], 3, 50);
        recording.masks = crate::tapes::parse("Type x\nMask /(a*)*\\1b/ \"x\"\n")
            .unwrap()
            .masks;
        let dir = scratch("mask");
        let error = write(&recording, &dir, &only(&[])).unwrap_err();
        assert!(
            matches!(
                error,
                WriteError::Mask {
                    line: 2,
                    source: PatternError::BacktrackLimit { .. }
                }
            ),
            "{error}"
        );
        // Nothing was written.
        assert!(!dir.exists());
        std::fs::create_dir_all(&dir).unwrap();
        let problems = check(&recording, &dir);
        assert!(
            matches!(&problems[..], [Problem::Mask { line: 2, .. }]),
            "{problems:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn requirements_list_what_a_run_needs() {
        let tape = crate::tapes::parse("Set Shell sh\nExec \"true\"\nOutput mp4\n").unwrap();
        let found = requirements(&tape, &WriteOptions::default());
        let programs: Vec<(&str, Purpose)> = found.iter().map(|r| (r.program, r.purpose)).collect();
        assert_eq!(
            programs,
            [
                ("sh", Purpose::Shell),
                ("sh", Purpose::Exec),
                ("ffmpeg", Purpose::Mp4)
            ]
        );
        assert!(found[0].is_met(), "{}", found[0]);
        // No MP4 asked for: no FFmpeg needed.
        let tape = crate::tapes::parse("Set Shell sh\nOutput gif\n").unwrap();
        assert_eq!(requirements(&tape, &WriteOptions::default()).len(), 1);
        let missing = Requirement {
            program: "fish",
            purpose: Purpose::Shell,
            availability: Availability::Missing,
        };
        assert!(!missing.is_met());
        assert!(missing.to_string().contains("not found"), "{missing}");
    }

    #[cfg(unix)]
    #[test]
    fn temporary_directories_are_fresh_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("perm").unwrap();
        let mode = std::fs::metadata(&dir.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let path = dir.0.clone();
        drop(dir);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn exec_reports_stderr_and_times_out() {
        let dir = std::env::temp_dir();
        let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string())];
        let limit = Duration::from_secs(10);
        assert!(exec("true", &dir, &env, limit, 3).is_ok());
        let error = exec("echo oops >&2; exit 2", &dir, &env, limit, 3).unwrap_err();
        assert!(
            matches!(&error, RecordError::Exec { line: 3, stderr, .. } if stderr == "oops"),
            "{error}"
        );
        // More error output than a pipe holds does not hang the command.
        let error = exec(
            "head -c 1000000 /dev/zero | tr '\\0' x >&2; exit 1",
            &dir,
            &env,
            limit,
            4,
        )
        .unwrap_err();
        let RecordError::Exec { stderr, .. } = &error else {
            panic!("{error}");
        };
        assert!(stderr.len() <= 64 * 1024);
        let started = Instant::now();
        let error = exec("sleep 30", &dir, &env, Duration::from_millis(300), 5).unwrap_err();
        assert!(
            matches!(error, RecordError::ExecTimeout { line: 5 }),
            "{error}"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
