//! Running a tape, and writing or checking what it produced.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::audio::{self, Audio};
use crate::keyboard::{Event as KeyEvent, Press};
use crate::render::{Look, cast, html, raster, svg, video};
use crate::screen::{Snapshot, Theme};
use crate::session::{FRAME_RATE, MAX_VIDEO, Session, Timeline};
use crate::tape::{Format, Output, Pattern, Shell, Step, Tape, TapeError};

/// The prompt the recorded shell shows; `run` waits for it.
const PROMPT: &str = "❯";
/// How long an `Exec` command may run.
const EXEC_TIMEOUT: Duration = Duration::from_secs(60);
/// How much of an `Exec` command's error output is kept for its report.
const EXEC_STDERR: u64 = 64 * 1024;
/// A held key's autorepeat unless the tape sets one (`Set KeyRepeat`): the
/// delay before the first repeat, then the interval between repeats.
pub const KEY_REPEAT: (Duration, Duration) =
    (Duration::from_millis(200), Duration::from_millis(33));
/// The text size of video frames unless the tape sets one, in pixels.
pub const FONT_SIZE: u16 = 16;

/// Whether `stem` may name a recording: its output directory, the prefix of
/// its cast, GIF and MP4, and its workspace. Not empty, `.` or `..`, and no
/// path separators, so everything written stays inside the output directory.
pub fn stem_allowed(stem: &str) -> bool {
    !stem.is_empty()
        && stem != "."
        && stem != ".."
        && !stem
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

fn stem_error(stem: &str) -> String {
    format!(
        "{stem:?} cannot name a recording: it must not be empty, . or .., \
         or contain / or \\"
    )
}

/// How a tape is run.
#[derive(Clone, Debug, Default)]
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

/// How a recording is presented: `Set WindowFrame`, `Set Caption` and
/// `Set KeyOverlay`, which `rich record`'s flags can override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    /// Draw the window frame (title bar and buttons) around stills and video.
    pub window: bool,
    /// A line of text under stills, video and the page's player.
    pub caption: Option<String>,
    /// Show each key as it is pressed, in video and the page's player.
    pub key_overlay: bool,
    /// The text size of video frames, in pixels (`Set FontSize`).
    pub font_size: u16,
}

impl Default for Presentation {
    fn default() -> Self {
        Presentation {
            window: true,
            caption: None,
            key_overlay: true,
            font_size: FONT_SIZE,
        }
    }
}

/// What a tape produced.
#[derive(Clone, Debug)]
pub struct Recording {
    /// The tape's title.
    pub title: String,
    /// How it is presented.
    pub presentation: Presentation,
    /// The tape's `Output` words; empty for [`Formats::DEFAULT`].
    pub outputs: Vec<Output>,
    /// The terminal's width in columns.
    pub columns: u16,
    /// The terminal's height in rows.
    pub rows: u16,
    /// Screenshots in the order they were taken.
    pub shots: Vec<(String, Snapshot)>,
    /// The tape's `Mask` rewrites, applied to text grids.
    pub masks: Vec<(fancy_regex::Regex, String)>,
    /// What happened, and the screens it showed.
    pub timeline: Timeline,
    /// Video frames a second: the tape's `Set Framerate` (or
    /// [`Options::frame_rate`]), else [`FRAME_RATE`].
    pub frame_rate: f64,
    /// The program's sound, on the video's clock, when the tape recorded
    /// it (`Set Audio on`, [`Options::audio`]) and the program played any
    /// while shown.
    pub audio: Option<Audio>,
}

/// A temporary directory, removed on drop.
struct Workspace(PathBuf);

impl Workspace {
    fn new(stem: &str) -> std::io::Result<Workspace> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("rich-record-{stem}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(path.join(".home"))?;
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
        Ok(Workspace(path))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The session's environment: pinned so recordings repeat.
fn environment(workspace: &Path, tape: &Tape, options: &Options) -> Vec<(String, String)> {
    let mut env = pinned_environment(workspace, tape, options);
    if tape.audio || options.audio {
        env.push((
            audio::ENV.into(),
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

/// Warnings about the machine a tape is about to be recorded on: a shell
/// that is missing, or a bash old enough (macOS ships 3.2) that its line
/// editing may differ from recordings made elsewhere.
pub fn warnings(tape: &Tape) -> Vec<String> {
    let mut out = Vec::new();
    if tape.shell == Shell::Bash {
        match bash_major() {
            Some(major) if major < 4 => out.push(format!(
                "bash {major} is older than 4 (macOS ships 3.2): line editing may \
                 differ from recordings made with a newer bash; install one (for \
                 example `brew install bash`) and put it first on PATH"
            )),
            Some(_) => {}
            None => out.push("bash was not found on PATH".into()),
        }
    }
    out
}

/// A failure of the terminal emulator, reported at `line`.
fn failed(session: &Session, line: usize) -> Result<(), TapeError> {
    match session.error() {
        Some(error) => Err(TapeError::new(
            line,
            format!("the terminal emulator failed: {error}"),
        )),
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

fn wait_for(
    session: &mut Session,
    held: &mut Held,
    pattern: &Pattern,
    limit: Duration,
    line: usize,
) -> Result<(), TapeError> {
    let io = |e: std::io::Error| TapeError::new(line, e.to_string());
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if session.seen(|screen| pattern.is_match(screen)) {
            return Ok(());
        }
        failed(session, line)?;
        if !session.alive() {
            break;
        }
        held.pause(session, Duration::from_millis(20)).map_err(io)?;
    }
    failed(session, line)?;
    Err(TapeError::new(
        line,
        format!(
            "timed out waiting for {pattern}; the screen shows:\n{}",
            session.contents()
        ),
    ))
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
) -> Result<(), TapeError> {
    let mut child = Command::new("sh")
        .args(["-c", command])
        .current_dir(workspace)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| TapeError::new(line, format!("Exec could not start: {e}")))?;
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
                return Err(TapeError::new(
                    line,
                    format!("Exec failed ({status}): {}", stderr()),
                ));
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(TapeError::new(
                    line,
                    format!("Exec timed out after {}s", limit.as_secs_f64()),
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(TapeError::new(line, format!("Exec failed: {error}")));
            }
        }
    }
}

/// Run `tape` (named `stem`) and record it.
pub fn record(tape: &Tape, stem: &str, options: &Options) -> Result<Recording, TapeError> {
    if !stem_allowed(stem) {
        return Err(TapeError::new(0, stem_error(stem)));
    }
    let io = |e: std::io::Error| TapeError::new(0, e.to_string());
    let workspace = Workspace::new(stem).map_err(io)?;
    let with_audio = tape.audio || options.audio;
    if with_audio {
        std::fs::create_dir_all(workspace.0.join(AUDIO_DIR)).map_err(io)?;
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
    .map_err(|e| TapeError::new(0, format!("cannot start {}: {e}", tape.shell.name())))?;
    let mut typing = Duration::from_millis(40);
    let mut timeout = Duration::from_secs(15);
    let prompt = Pattern::Text(PROMPT.into());
    let mut shots = Vec::new();
    let frame_rate = options.frame_rate.or(tape.frame_rate).unwrap_or(FRAME_RATE);
    session.set_frame_rate(frame_rate);
    session.set_kitty_keyboard(tape.kitty_keyboard);
    let mut held = Held::new(tape.key_repeat.unwrap_or(KEY_REPEAT));
    // Start hidden, on a cleared screen at the prompt.
    wait_for(&mut session, &mut held, &prompt, timeout, 0)?;
    session.send("clear\r", None).map_err(io)?;
    std::thread::sleep(Duration::from_millis(200));
    wait_for(&mut session, &mut held, &prompt, timeout, 0)?;
    session.show();
    for (line, step) in &tape.steps {
        let io = |e: std::io::Error| TapeError::new(*line, e.to_string());
        // A `Wait` matches anything shown since the step before it began, so
        // fast output that scrolls past between polls is not missed.
        if !matches!(step, Step::Wait { .. }) {
            session.mark();
        }
        match step {
            Step::TypingDelay(delay) => typing = *delay,
            Step::Timeout(limit) => timeout = *limit,
            Step::Type(text) => {
                for c in text.chars() {
                    // As typed on a keyboard: a press and, when the program
                    // hears them, a release.
                    let flags = session.keyboard_flags();
                    let key = Press::Char(c);
                    let bytes = match key.bytes(KeyEvent::Press, flags) {
                        Some(press) if flags != 0 && !c.is_control() => {
                            press + &key.bytes(KeyEvent::Release, flags).unwrap_or_default()
                        }
                        _ => c.to_string(),
                    };
                    session.send(&bytes, None).map_err(io)?;
                    held.pause(&mut session, typing).map_err(io)?;
                }
            }
            Step::Key { key, count } => {
                let key = Press::Key(*key);
                for _ in 0..*count {
                    let flags = session.keyboard_flags();
                    let mut bytes = key.bytes(KeyEvent::Press, flags).unwrap_or_default();
                    bytes += &key.bytes(KeyEvent::Release, flags).unwrap_or_default();
                    session.send(&bytes, Some(key.label())).map_err(io)?;
                    held.pause(&mut session, typing.max(Duration::from_millis(120)))
                        .map_err(io)?;
                }
            }
            Step::KeyDown(key) => held.press(&mut session, *key).map_err(io)?,
            Step::KeyUp(key) => {
                if !held.release(&mut session, *key).map_err(io)? {
                    return Err(TapeError::new(
                        *line,
                        format!(
                            "KeyUp {}: the key is not held (KeyDown it first)",
                            key.label()
                        ),
                    ));
                }
            }
            Step::Hold { key, duration } => {
                held.press(&mut session, *key).map_err(io)?;
                held.pause(&mut session, *duration).map_err(io)?;
                held.release(&mut session, *key).map_err(io)?;
            }
            Step::Mouse(mouse) => {
                for _ in 0..mouse.count {
                    for (i, report) in mouse.reports().iter().enumerate() {
                        let label = (i == 0).then(|| mouse.label());
                        session.send(report, label).map_err(io)?;
                        held.pause(&mut session, Duration::from_millis(30))
                            .map_err(io)?;
                    }
                    held.pause(&mut session, typing.max(Duration::from_millis(120)))
                        .map_err(io)?;
                }
            }
            Step::Sleep(delay) => held.pause(&mut session, *delay).map_err(io)?,
            Step::Wait {
                pattern,
                timeout: limit,
            } => wait_for(
                &mut session,
                &mut held,
                pattern,
                limit.unwrap_or(timeout),
                *line,
            )?,
            Step::Screenshot(name) => {
                // Let a repaint in flight land.
                held.pause(&mut session, Duration::from_millis(150))
                    .map_err(io)?;
                shots.push((name.clone(), session.snapshot()));
            }
            Step::Hide => session.hide(),
            Step::Show => session.show(),
            Step::Resize { columns, rows } => session.resize(*columns, *rows).map_err(io)?,
            Step::Write { path, content } => {
                // `parse` checks this too; a tape built in code may not.
                if !crate::tape::write_path_allowed(path) {
                    return Err(TapeError::new(
                        *line,
                        format!("Write path {path:?} must be relative and stay in the workspace"),
                    ));
                }
                let target = workspace.0.join(path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(io)?;
                }
                std::fs::write(target, content).map_err(io)?;
            }
            Step::Exec(command) => exec(command, &workspace.0, &env, EXEC_TIMEOUT, *line)?,
        }
        failed(&session, *line)?;
    }
    held.release_all(&mut session).map_err(io)?;
    std::thread::sleep(Duration::from_millis(300));
    failed(&session, 0)?;
    session.hide();
    let spans = session.spans();
    let timeline = session.finish();
    let audio = if with_audio {
        let zero = timeline.frames.first().map_or(0.0, |(t, _)| *t);
        audio::compose(&audio::read_dir(&workspace.0.join(AUDIO_DIR)), &spans, zero)
    } else {
        None
    };
    if shots.is_empty() {
        return Err(TapeError::new(0, "the tape takes no Screenshot"));
    }
    Ok(Recording {
        title: tape.title.clone().unwrap_or_else(|| stem.to_string()),
        presentation: Presentation {
            window: tape.window_frame.unwrap_or(true),
            caption: tape.caption.clone(),
            key_overlay: tape.key_overlay.unwrap_or(true),
            font_size: tape.font_size.unwrap_or(FONT_SIZE),
        },
        outputs: tape.outputs.clone(),
        columns: tape.columns,
        rows: tape.rows,
        shots,
        masks: tape.masks.clone(),
        timeline,
        frame_rate,
        audio,
    })
}

impl Recording {
    /// A screenshot's text grid, with the tape's masks applied.
    pub fn text_grid(&self, snapshot: &Snapshot) -> String {
        crate::tape::apply_masks(&self.masks, &snapshot.text_grid())
    }

    /// The formats the tape asks for: its `Output` formats, or
    /// [`Formats::DEFAULT`] (every format but the APNG) when it has none.
    /// `rich record` writes these, less `--no-video`, when no `--format` is
    /// given.
    pub fn default_formats(&self) -> Formats {
        if self.outputs.is_empty() {
            return Formats::DEFAULT;
        }
        let mut tape = Formats::NONE;
        for output in &self.outputs {
            tape.set(output.format, true);
        }
        tape
    }

    /// The formats to write: the tape's `Output` formats that `requested`
    /// also allows, or `requested` itself when the tape has no `Output`.
    /// Pass [`Recording::default_formats`] for the tape's own choice.
    pub fn formats(&self, requested: Formats) -> Formats {
        if self.outputs.is_empty() {
            return requested;
        }
        self.default_formats().intersect(requested)
    }

    /// The file a per-tape `format` is written to, relative to the output
    /// directory: the path the tape's `Output` gave, else `<stem>.<ext>`.
    pub fn output_path(&self, format: Format, stem: &str) -> String {
        self.outputs
            .iter()
            .rev()
            .filter(|output| output.format == format)
            .find_map(|output| output.path.clone())
            .unwrap_or_else(|| format!("{stem}.{}", format.extension()))
    }
}

/// Which files [`write`] produces. Text grids are always written: `--check`
/// needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Formats {
    /// A PNG per screenshot.
    pub png: bool,
    /// An SVG per screenshot.
    pub svg: bool,
    /// The asciinema cast.
    pub cast: bool,
    /// A GIF of the recording.
    pub gif: bool,
    /// An animated PNG.
    pub apng: bool,
    /// Only when FFmpeg is installed.
    pub mp4: bool,
    /// The page with a player and the screenshots.
    pub html: bool,
}

impl Formats {
    /// Every format.
    pub const ALL: Formats = Formats {
        png: true,
        svg: true,
        cast: true,
        gif: true,
        apng: true,
        mp4: true,
        html: true,
    };
    /// What a tape with no `Output` writes: every format but the APNG,
    /// which is written only when an `Output` or the caller names it.
    pub const DEFAULT: Formats = Formats {
        apng: false,
        ..Formats::ALL
    };
    /// Everything but video encoding.
    pub const NO_VIDEO: Formats = Formats {
        gif: false,
        apng: false,
        mp4: false,
        ..Formats::ALL
    };
    /// Text grids only.
    pub const NONE: Formats = Formats {
        png: false,
        svg: false,
        cast: false,
        gif: false,
        apng: false,
        mp4: false,
        html: false,
    };

    /// Whether `format` is written.
    pub fn contains(self, format: Format) -> bool {
        match format {
            Format::Png => self.png,
            Format::Svg => self.svg,
            Format::Cast => self.cast,
            Format::Gif => self.gif,
            Format::Apng => self.apng,
            Format::Mp4 => self.mp4,
            Format::Html => self.html,
        }
    }

    /// Write `format` or not.
    pub fn set(&mut self, format: Format, on: bool) {
        match format {
            Format::Png => self.png = on,
            Format::Svg => self.svg = on,
            Format::Cast => self.cast = on,
            Format::Gif => self.gif = on,
            Format::Apng => self.apng = on,
            Format::Mp4 => self.mp4 = on,
            Format::Html => self.html = on,
        }
    }

    /// The formats in both.
    #[must_use]
    pub fn intersect(self, other: Formats) -> Formats {
        let mut out = Formats::NONE;
        for format in Format::ALL {
            out.set(format, self.contains(format) && other.contains(format));
        }
        out
    }
}

/// The screenshots [`write`] last wrote into `dir`, from the `screenshots`
/// list in its `provenance.json`.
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
        .filter(|name| crate::tape::screenshot_name_allowed(name))
        .map(str::to_string)
        .collect()
}

/// Names of committed screenshots the recording no longer takes: those the
/// last [`write`] listed in `provenance.json` and this recording does not
/// take. Other files in the directory are never counted, or removed, however
/// they are named.
pub fn orphans(recording: &Recording, dir: &Path) -> Vec<String> {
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

/// A difference `check` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The screenshot's text differs from `<name>.txt`: a unified-style diff.
    Differs {
        /// The screenshot's name.
        name: String,
        /// The diff.
        diff: String,
    },
    /// A committed screenshot the tape no longer takes.
    Orphaned {
        /// The screenshot's name.
        name: String,
    },
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Differs { name, diff } => write!(f, "screenshot {name} differs\n{diff}"),
            Problem::Orphaned { name } => {
                write!(
                    f,
                    "committed screenshot {name} is no longer taken; regenerate to remove it"
                )
            }
        }
    }
}

/// Compare each screenshot's text grid with `dir/<name>.txt`.
pub fn check(recording: &Recording, dir: &Path) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (name, snapshot) in &recording.shots {
        let got = recording.text_grid(snapshot);
        let want = std::fs::read_to_string(dir.join(format!("{name}.txt"))).unwrap_or_default();
        if got != want {
            let diff =
                rich_ext::diff::engine::TextDiff::new(&want, &got).unified("committed", "this run");
            problems.push(Problem::Differs {
                name: name.clone(),
                diff,
            });
        }
    }
    problems.extend(
        orphans(recording, dir)
            .into_iter()
            .map(|name| Problem::Orphaned { name }),
    );
    problems
}

/// FNV-1a, 64-bit: a stable fingerprint of the tape for provenance.
fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn invalid(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message)
}

/// An error unless an image of `columns` x `rows` cells, drawn with
/// `options`, fits in [`raster::MAX_PIXELS`].
fn check_pixels(
    columns: usize,
    rows: usize,
    fonts: &raster::Fonts,
    options: &raster::Frame<'_>,
) -> std::io::Result<()> {
    let (width, height) = raster::size(columns, rows, fonts, options);
    if width.saturating_mul(height) > raster::MAX_PIXELS {
        return Err(invalid(format!(
            "an image of {columns}x{rows} cells would be {width}x{height} pixels, more than \
             {} million; use a smaller Size or font",
            raster::MAX_PIXELS / 1_000_000
        )));
    }
    Ok(())
}

/// What [`write_selected`] produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    /// The formats written: the tape's `Output` formats that the caller also
    /// allowed (see [`Recording::formats`]).
    pub formats: Formats,
    /// The files written.
    pub paths: Vec<PathBuf>,
    /// Files those formats called for that could not be made.
    pub skipped: Vec<Skipped>,
}

impl Written {
    /// Whether every file the selected formats called for was written.
    pub fn is_complete(&self) -> bool {
        self.skipped.is_empty()
    }
}

/// A file [`write_selected`] could not make, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// Its format.
    pub format: Format,
    /// Where it would have been written.
    pub path: PathBuf,
    /// Why it was not.
    pub reason: String,
}

/// A recording's sound written for FFmpeg to read, removed on drop.
struct SoundFile {
    path: PathBuf,
    offset: f64,
}

impl SoundFile {
    fn write(audio: &Audio, stem: &str) -> std::io::Result<SoundFile> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "rich-record-{stem}-{}-{nanos}.wav",
            std::process::id()
        ));
        std::fs::write(&path, audio.wav(false))?;
        Ok(SoundFile {
            path,
            offset: audio.offset,
        })
    }
}

impl Drop for SoundFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Where the WAV of a recording's sound goes, relative to the output
/// directory: beside the first of its GIF, APNG, page and cast written
/// (`demo.gif` gives `demo.wav`), or, with none of them, beside an MP4
/// that could not be made. `None` when only an MP4 (which carries the
/// sound) or only stills are written.
pub fn wav_path(
    recording: &Recording,
    stem: &str,
    formats: Formats,
    mp4_written: bool,
) -> Option<String> {
    let beside = [
        (formats.gif, Format::Gif),
        (formats.apng, Format::Apng),
        (formats.html, Format::Html),
        (formats.cast, Format::Cast),
        (formats.mp4 && !mp4_written, Format::Mp4),
    ]
    .into_iter()
    .find_map(|(on, format)| on.then_some(format))?;
    let path = recording.output_path(beside, stem);
    let path = Path::new(&path).with_extension("wav");
    Some(path.to_string_lossy().into_owned())
}

/// Write the files the tape asks for: [`write`] with the tape's `Output`
/// formats that `allowed` also permits ([`Recording::formats`]), so a tape
/// that names `Output demo.png` writes a PNG and not every format. Pass
/// [`Recording::default_formats`] to honour the tape alone: a tape with no
/// `Output` then writes every format but the APNG. [`Formats::ALL`] lets
/// such a tape write the APNG too.
///
/// An MP4 needs FFmpeg. When the selected formats include one and FFmpeg is
/// not installed, nothing fails: the MP4 is listed in [`Written::skipped`],
/// so a caller that needs the video can check [`Written::is_complete`]
/// rather than equate a successful write with a produced file.
pub fn write_selected(
    recording: &Recording,
    dir: &Path,
    stem: &str,
    allowed: Formats,
    fonts: &raster::Fonts,
    theme: &Theme,
    provenance: Option<(&Path, &[u8])>,
) -> std::io::Result<Written> {
    let formats = recording.formats(allowed);
    // Without FFmpeg no MP4 is encoded, so none is validated either: a
    // recording too long or too large for video still writes the rest and
    // reports the MP4 skipped.
    let encode = Formats {
        mp4: formats.mp4 && video::ffmpeg_available(),
        ..formats
    };
    let mut paths = write(recording, dir, stem, encode, fonts, theme, provenance)?;
    // A video that could not be made, with nothing else to put its sound
    // beside: the WAV takes its place.
    if let Some(audio) = &recording.audio
        && formats.mp4
        && !encode.mp4
        && wav_path(recording, stem, encode, false).is_none()
        && let Some(name) = wav_path(recording, stem, formats, false)
    {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, audio.wav(true))?;
        paths.push(path);
    }
    let mut skipped = Vec::new();
    if formats.mp4 {
        let path = dir.join(recording.output_path(Format::Mp4, stem));
        if !paths.contains(&path) {
            skipped.push(Skipped {
                format: Format::Mp4,
                path,
                reason: "ffmpeg not found".into(),
            });
        }
    }
    Ok(Written {
        formats,
        paths,
        skipped,
    })
}

/// Write the recording's files into `dir`, removing screenshots the last
/// write listed that this recording no longer takes. With `provenance`, the
/// written `provenance.json` lists the screenshots for the next write.
/// Returns the paths written.
///
/// `formats` is used as given: a tape's `Output` lines are not applied here.
/// [`write_selected`] applies them, and reports a skipped MP4.
///
/// Refused before anything is written: a `stem` that [`stem_allowed`]
/// refuses, a GIF, MP4 or HTML page of a recording longer than
/// [`crate::session::MAX_VIDEO`], and images too large to draw.
pub fn write(
    recording: &Recording,
    dir: &Path,
    stem: &str,
    formats: Formats,
    fonts: &raster::Fonts,
    theme: &Theme,
    provenance: Option<(&Path, &[u8])>,
) -> std::io::Result<Vec<PathBuf>> {
    if !stem_allowed(stem) {
        return Err(invalid(stem_error(stem)));
    }
    // The HTML page's player plays the same timeline, so it would stop at the
    // cut as silently as a video would.
    let video = formats.gif || formats.apng || formats.mp4 || formats.html;
    if video && recording.timeline.truncated {
        return Err(invalid(format!(
            "the recording is longer than {}s, too long for video; record it without \
             GIF, APNG, MP4 or the HTML player (--no-video), or shorten the tape",
            MAX_VIDEO.as_secs()
        )));
    }
    let presentation = &recording.presentation;
    let look = Look {
        title: &recording.title,
        window: presentation.window,
        caption: presentation.caption.as_deref(),
        text_size: f32::from(presentation.font_size),
    };
    let still = raster::Frame {
        title: &recording.title,
        key: None,
        size: 28.0,
        window: look.window,
        caption: look.caption,
    };
    if formats.png {
        for (_, snapshot) in &recording.shots {
            check_pixels(snapshot.columns(), snapshot.rows.len(), fonts, &still)?;
        }
    }
    let samples = if video {
        video::sample_with(
            &recording.timeline,
            recording.frame_rate,
            presentation.key_overlay,
        )
    } else {
        Vec::new()
    };
    let (video_width, video_height) = video::size(&recording.timeline, &samples, fonts, &look);
    if video_width.saturating_mul(video_height) > raster::MAX_PIXELS {
        return Err(invalid(format!(
            "video frames would be {video_width}x{video_height} pixels, more than {} million; \
             use a smaller Size or font",
            raster::MAX_PIXELS / 1_000_000
        )));
    }
    std::fs::create_dir_all(dir)?;
    for name in orphans(recording, dir) {
        for suffix in ["txt", "png", "svg"] {
            let _ = std::fs::remove_file(dir.join(format!("{name}.{suffix}")));
        }
    }
    let mut written = Vec::new();
    let save = |written: &mut Vec<PathBuf>, name: String, bytes: &[u8]| -> std::io::Result<()> {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
        written.push(path);
        Ok(())
    };
    for (name, snapshot) in &recording.shots {
        save(
            &mut written,
            format!("{name}.txt"),
            recording.text_grid(snapshot).as_bytes(),
        )?;
        if formats.svg {
            save(
                &mut written,
                format!("{name}.svg"),
                svg::svg(snapshot, theme, &look).as_bytes(),
            )?;
        }
        if formats.png {
            save(
                &mut written,
                format!("{name}.png"),
                &raster::render(snapshot, theme, fonts, &still).png(),
            )?;
        }
    }
    if formats.cast {
        let cast = cast::cast(
            &recording.timeline,
            recording.columns,
            recording.rows,
            &recording.title,
            theme,
        );
        save(
            &mut written,
            recording.output_path(Format::Cast, stem),
            cast.as_bytes(),
        )?;
    }
    if formats.html {
        let page = html::page(
            &look,
            &recording.shots,
            &recording.timeline,
            theme,
            presentation.key_overlay,
        );
        save(
            &mut written,
            recording.output_path(Format::Html, stem),
            page.as_bytes(),
        )?;
    }
    let mp4_path = dir.join(recording.output_path(Format::Mp4, stem));
    if formats.mp4
        && let Some(parent) = mp4_path.parent()
    {
        std::fs::create_dir_all(parent)?;
    }
    let encode_mp4 = formats.mp4 && video::ffmpeg_available();
    // The MP4's sound track, from a WAV FFmpeg reads beside the frames.
    let sound = match &recording.audio {
        Some(audio) if encode_mp4 => Some(SoundFile::write(audio, stem)?),
        _ => None,
    };
    let mut mp4 = if encode_mp4 {
        Some(video::Mp4::start_with_sound(
            &mp4_path,
            video_width,
            video_height,
            recording.frame_rate,
            sound.as_ref().map(|s| (s.path.as_path(), s.offset)),
        )?)
    } else {
        None
    };
    let apng_path = dir.join(recording.output_path(Format::Apng, stem));
    let mut apng = if formats.apng && !samples.is_empty() {
        if let Some(parent) = apng_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::io::BufWriter::new(std::fs::File::create(&apng_path)?);
        Some(raster::Apng::start(
            file,
            video_width,
            video_height,
            samples.len(),
        )?)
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
    if formats.gif {
        let gif_path = dir.join(recording.output_path(Format::Gif, stem));
        if let Some(parent) = gif_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::io::BufWriter::new(std::fs::File::create(&gif_path)?);
        // The GIF draws every frame twice; the others take them on the first.
        let mut pass = 0;
        raster::gif_streamed(
            video_width,
            video_height,
            |sink| {
                pass += 1;
                video::render_each(timeline, &samples, theme, fonts, &look, &mut |canvas, s| {
                    if pass == 1 {
                        others(&canvas, s)?;
                    }
                    sink(canvas, s)
                })
            },
            &mut file,
        )?;
        std::io::Write::flush(&mut file)?;
        written.push(gif_path);
    } else if encode_others {
        video::render_each(timeline, &samples, theme, fonts, &look, &mut |canvas, s| {
            others(&canvas, s)
        })?;
    }
    let mp4_written = mp4.is_some();
    if let Some(mp4) = mp4 {
        mp4.finish()?;
    }
    drop(sound);
    // The other outputs have no sound of their own: a WAV beside them.
    if let Some(audio) = &recording.audio
        && let Some(path) = wav_path(recording, stem, formats, mp4_written)
    {
        save(&mut written, path, &audio.wav(true))?;
    }
    if let Some(apng) = apng {
        apng.finish()?;
        written.push(apng_path);
    }
    if let Some((tape_path, tape_bytes)) = provenance {
        let output = |program: &str, args: &[&str]| {
            Command::new(program)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let screenshots: Vec<&str> = recording
            .shots
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        let json = json!({
            "tape": tape_path.display().to_string(),
            "tape_fnv1a64": fingerprint(tape_bytes),
            "recorder": format!("rs-rich-record {}", env!("CARGO_PKG_VERSION")),
            "rich": output("rich", &["--version"]),
            "commit": output("git", &["rev-parse", "HEAD"]),
            "screenshots": screenshots,
            "note": "Every frame is real output of the program under test on a PTY.",
        });
        save(
            &mut written,
            "provenance.json".into(),
            format!("{:#}\n", json).as_bytes(),
        )?;
    }
    if mp4_written {
        written.push(mp4_path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording() -> Recording {
        let mut parser = vt100::Parser::new(3, 10, 0);
        parser.process(b"hi");
        let snapshot = Snapshot::from_screen(parser.screen(), &Theme::default());
        Recording {
            title: "t".into(),
            presentation: Presentation::default(),
            outputs: Vec::new(),
            columns: 10,
            rows: 3,
            shots: vec![("shot".into(), snapshot.clone())],
            masks: Vec::new(),
            frame_rate: FRAME_RATE,
            timeline: Timeline {
                frames: vec![(0.0, crate::screen::Packed::from(&snapshot))],
                ..Timeline::default()
            },
            audio: None,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rich-record-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    const TEXT_ONLY: Formats = Formats::NONE;

    #[test]
    fn stems_cannot_leave_the_output_directory() {
        for stem in ["", ".", "..", "a/b", "a\\b", "../x", "x\u{0}"] {
            assert!(!stem_allowed(stem), "{stem:?}");
        }
        for stem in ["demo", "my demo", ".hidden", "a..b", "v1.2"] {
            assert!(stem_allowed(stem), "{stem:?}");
        }
        let dir = scratch("stem");
        let fonts = raster::Fonts::embedded();
        let error = write(
            &recording(),
            &dir,
            "..",
            TEXT_ONLY,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        // Refused before anything was written.
        assert!(!dir.exists());
        let tape = crate::tape::parse("Screenshot x").unwrap();
        let error = record(&tape, "a/b", &Options::default()).unwrap_err();
        assert!(error.message.contains("cannot name a recording"), "{error}");
    }

    #[test]
    fn a_recording_too_long_for_video_says_so() {
        let mut recording = recording();
        recording.timeline.truncated = true;
        let dir = scratch("long");
        let fonts = raster::Fonts::embedded();
        let gif = Formats {
            gif: true,
            ..TEXT_ONLY
        };
        let error = write(
            &recording,
            &dir,
            "long",
            gif,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("too long for video"), "{error}");
        assert!(!dir.exists());
        // The HTML player plays the same cut timeline: refused too.
        let html = Formats {
            html: true,
            ..TEXT_ONLY
        };
        let error = write(
            &recording,
            &dir,
            "long",
            html,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("too long for video"), "{error}");
        assert!(!dir.exists());
        // Without video it is written.
        write(
            &recording,
            &dir,
            "long",
            TEXT_ONLY,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        assert!(dir.join("shot.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gif_is_written_by_streaming() {
        let dir = scratch("gif");
        let fonts = raster::Fonts::embedded();
        let gif = Formats {
            gif: true,
            ..TEXT_ONLY
        };
        let written = write(
            &recording(),
            &dir,
            "g",
            gif,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        assert!(written.iter().any(|p| p.ends_with("g.gif")), "{written:?}");
        let bytes = std::fs::read(dir.join("g.gif")).unwrap();
        assert!(bytes.starts_with(b"GIF89a"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outputs_choose_formats_and_files() {
        let mut recording = recording();
        assert_eq!(recording.formats(Formats::ALL), Formats::ALL);
        assert_eq!(recording.default_formats(), Formats::DEFAULT);
        recording.outputs = crate::tape::parse("Output gif html\nOutput pages/t.html\n")
            .unwrap()
            .outputs;
        let chosen = recording.formats(Formats::ALL);
        assert!(chosen.gif && chosen.html && !chosen.png && !chosen.cast);
        // A run that skips video still skips it.
        let chosen = recording.formats(Formats::NO_VIDEO);
        assert!(!chosen.gif && chosen.html);
        assert_eq!(recording.output_path(Format::Html, "s"), "pages/t.html");
        assert_eq!(recording.output_path(Format::Gif, "s"), "s.gif");
        let dir = scratch("outputs");
        let fonts = raster::Fonts::embedded();
        let html = Formats {
            html: true,
            ..TEXT_ONLY
        };
        let written = write(
            &recording,
            &dir,
            "s",
            recording.formats(html),
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        assert!(dir.join("pages/t.html").exists(), "{written:?}");
        assert!(dir.join("shot.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_ffmpeg_a_long_recording_reports_the_video_skipped() {
        let mut recording = recording();
        recording.timeline.truncated = true;
        recording.outputs = crate::tape::parse("Output mp4\n").unwrap().outputs;
        let dir = scratch("selected-long");
        let result = write_selected(
            &recording,
            &dir,
            "s",
            Formats::ALL,
            &raster::Fonts::embedded(),
            &Theme::default(),
            None,
        );
        if video::ffmpeg_available() {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("too long for video"), "{error}");
        } else {
            let written = result.unwrap();
            assert!(written.formats.mp4, "{written:?}");
            assert_eq!(written.skipped.len(), 1, "{written:?}");
            assert_eq!(written.skipped[0].reason, "ffmpeg not found");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_apng_is_written_only_when_asked() {
        let mut recording = recording();
        // No `Output`: every format but the APNG.
        assert_eq!(recording.default_formats(), Formats::DEFAULT);
        const {
            assert!(!Formats::DEFAULT.apng && Formats::DEFAULT.gif && Formats::DEFAULT.mp4);
            assert!(Formats::ALL.apng);
        }
        let fonts = raster::Fonts::embedded();
        let video = Formats {
            gif: true,
            apng: true,
            ..TEXT_ONLY
        };
        let run = |recording: &Recording, allowed: Formats, name: &str| {
            let dir = scratch(name);
            let written = write_selected(
                recording,
                &dir,
                "s",
                allowed,
                &fonts,
                &Theme::default(),
                None,
            )
            .unwrap();
            let apng = dir.join("s.apng").exists();
            assert_eq!(apng, written.formats.apng, "{written:?}");
            assert!(dir.join("s.gif").exists() || !written.formats.gif);
            let _ = std::fs::remove_dir_all(&dir);
            (written.formats, apng)
        };
        // The default: a GIF and no APNG.
        let (formats, apng) = run(
            &recording,
            recording.default_formats().intersect(video),
            "apng-default",
        );
        assert!(formats.gif && !apng);
        // `--format apng` (or `all`): asked for, so written.
        let (_, apng) = run(&recording, video, "apng-format");
        assert!(apng);
        // `Output apng` asks for it too.
        recording.outputs = crate::tape::parse("Output apng\n").unwrap().outputs;
        assert!(recording.default_formats().apng && !recording.default_formats().gif);
        let (formats, apng) = run(&recording, recording.default_formats(), "apng-output");
        assert!(apng && !formats.gif && !formats.png);
    }

    #[test]
    fn write_selected_honours_the_tape_and_reports_a_skipped_video() {
        let mut recording = recording();
        recording.outputs = crate::tape::parse("Output png\n").unwrap().outputs;
        let dir = scratch("selected");
        let fonts = raster::Fonts::embedded();
        let written = write_selected(
            &recording,
            &dir,
            "s",
            Formats::ALL,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        // The tape names a PNG, so ALL does not add the other formats.
        assert!(written.formats.png && !written.formats.svg && !written.formats.gif);
        assert!(dir.join("shot.png").exists() && !dir.join("shot.svg").exists());
        assert!(!dir.join("s.cast").exists());
        assert!(written.is_complete(), "{written:?}");
        let _ = std::fs::remove_dir_all(&dir);

        recording.outputs = crate::tape::parse("Output mp4\n").unwrap().outputs;
        let dir = scratch("selected-mp4");
        let written = write_selected(
            &recording,
            &dir,
            "s",
            Formats::ALL,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        let mp4 = dir.join("s.mp4");
        if video::ffmpeg_available() {
            assert!(
                written.is_complete() && written.paths.contains(&mp4),
                "{written:?}"
            );
        } else {
            assert_eq!(
                written.skipped,
                [Skipped {
                    format: Format::Mp4,
                    path: mp4.clone(),
                    reason: "ffmpeg not found".into(),
                }]
            );
            assert!(!written.is_complete() && !mp4.exists());
        }
        // Allowing no video drops the MP4 rather than reporting it skipped.
        let written = write_selected(
            &recording,
            &dir,
            "s",
            Formats::NO_VIDEO,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        assert!(!written.formats.mp4 && written.is_complete());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presentation_reaches_the_stills() {
        let mut recording = recording();
        let dir = scratch("look");
        let fonts = raster::Fonts::embedded();
        let stills = Formats {
            png: true,
            svg: true,
            ..TEXT_ONLY
        };
        write(
            &recording,
            &dir,
            "l",
            stills,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        let framed = std::fs::read(dir.join("shot.png")).unwrap();
        let svg = std::fs::read_to_string(dir.join("shot.svg")).unwrap();
        assert!(svg.contains("#ff5f57"));
        recording.presentation = Presentation {
            window: false,
            caption: Some("A caption".into()),
            key_overlay: false,
            ..Presentation::default()
        };
        write(
            &recording,
            &dir,
            "l",
            stills,
            &fonts,
            &Theme::default(),
            None,
        )
        .unwrap();
        let bare = std::fs::read(dir.join("shot.png")).unwrap();
        let svg = std::fs::read_to_string(dir.join("shot.svg")).unwrap();
        assert!(!svg.contains("#ff5f57") && svg.contains("A&#160;caption"));
        assert_ne!(framed, bare);
        // The text grid does not change with the presentation.
        assert_eq!(
            std::fs::read_to_string(dir.join("shot.txt")).unwrap(),
            "hi\n\n\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn exec_reports_stderr_and_times_out() {
        let dir = std::env::temp_dir();
        let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string())];
        let limit = Duration::from_secs(10);
        assert!(exec("true", &dir, &env, limit, 3).is_ok());
        let error = exec("echo oops >&2; exit 2", &dir, &env, limit, 3).unwrap_err();
        assert_eq!(error.line, 3);
        assert!(error.message.contains("oops"), "{error}");
        // More error output than a pipe holds does not hang the command.
        let error = exec(
            "head -c 1000000 /dev/zero | tr '\\0' x >&2; exit 1",
            &dir,
            &env,
            limit,
            4,
        )
        .unwrap_err();
        assert!(
            error.message.starts_with("Exec failed"),
            "{}",
            error.message
        );
        assert!(error.message.len() < 70 * 1024);
        let started = Instant::now();
        let error = exec("sleep 30", &dir, &env, Duration::from_millis(300), 5).unwrap_err();
        assert!(error.message.contains("timed out"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
