//! When the terminal is not interactive (#492): detect it, and degrade
//! without control sequences and without blocking.
//!
//! A component needs a terminal on both ends: keys from stdin, repaints on
//! stdout. With either redirected, under CI, with `TERM=dumb`, or when the
//! caller says so, [`run`](crate::run) does not start the terminal session.
//! It follows the [`Fallback`] instead: ask line by line, return the
//! component's default, or fail with the reason.
//!
//! The order [`Policy::detect_for`] decides in, and what each step
//! answers, is documented at the crate root's "Without a terminal".

#[cfg(target_arch = "wasm32")]
use crate::crossterm_stub as crossterm;
use std::fmt;
use std::io::{BufRead, IsTerminal, Write};

/// Why a session is not interactive.
///
/// `#[non_exhaustive]`: a later minor may add reasons (a hung-up terminal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reason {
    /// Standard input is not a terminal (and keys are not read from the
    /// controlling terminal: [`Policy::tty_keys`] is off).
    StdinNotTerminal,
    /// Standard output, the stream painted to, is not a terminal.
    StdoutNotTerminal,
    /// Painting to standard error ([`Output::Stderr`](crate::session::Output)),
    /// which is not a terminal.
    StderrNotTerminal,
    /// Neither standard input nor a controlling terminal to read keys from.
    NoTerminal,
    /// `CI` is set (and not `0` or `false`).
    Ci,
    /// `TERM=dumb`.
    DumbTerminal,
    /// The caller asked for it ([`Policy::interactive`] is `Some(false)`).
    Requested,
    /// `RICH_A11Y` names `screen-reader`: the line prompts, which a screen
    /// reader reads best, instead of a painted view.
    ScreenReader,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Reason::StdinNotTerminal => "standard input is not a terminal",
            Reason::StdoutNotTerminal => "standard output is not a terminal",
            Reason::StderrNotTerminal => "standard error is not a terminal",
            Reason::NoTerminal => "there is no terminal to read keys from",
            Reason::Ci => "running under CI",
            Reason::DumbTerminal => "TERM is dumb",
            Reason::Requested => "interactive mode is turned off",
            Reason::ScreenReader => "RICH_A11Y asks for a screen reader",
        })
    }
}

/// What to do when the terminal is not interactive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fallback {
    /// Ask line by line on stdin and stderr, through
    /// [`Component::prompt`](crate::Component::prompt); a component without
    /// a line form uses its default instead.
    #[default]
    Prompt,
    /// Return [`Component::default_value`](crate::Component::default_value).
    Default,
    /// Fail with [`NotInteractive::Terminal`].
    Error,
}

/// How [`run`](crate::run) decides whether to be interactive.
///
/// `Policy::default()` and the setters:
///
/// ```
/// use rich_interact::{Fallback, Policy};
///
/// let policy = Policy::default().fallback(Fallback::Default).tty_keys(true);
/// assert_eq!(policy.fallback, Fallback::Default);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Policy {
    /// `Some(true)` forces interactive mode (when both ends are terminals
    /// anyway: raw mode needs one), `Some(false)` forbids it, `None` detects.
    pub interactive: Option<bool>,
    /// What to do when the terminal is not interactive.
    pub fallback: Fallback,
    /// Read keys from the controlling terminal when standard input is a
    /// pipe, as pagers and pickers do: `ls | app` can still be driven from
    /// the keyboard. Off by default, which degrades whenever standard input
    /// is redirected.
    pub tty_keys: bool,
}

impl Policy {
    /// This policy, forcing (`Some(true)`), forbidding (`Some(false)`) or
    /// detecting (`None`) interactive mode.
    #[must_use]
    pub fn interactive(mut self, interactive: Option<bool>) -> Policy {
        self.interactive = interactive;
        self
    }

    /// This policy with another fallback.
    #[must_use]
    pub fn fallback(mut self, fallback: Fallback) -> Policy {
        self.fallback = fallback;
        self
    }

    /// This policy reading keys from the controlling terminal when
    /// standard input is a pipe, or not.
    #[must_use]
    pub fn tty_keys(mut self, tty_keys: bool) -> Policy {
        self.tty_keys = tty_keys;
        self
    }

    /// Detect from the process's own stdin, stdout and environment.
    pub fn detect(&self) -> Result<(), Reason> {
        self.decide(
            std::io::stdin().is_terminal(),
            std::io::stdout().is_terminal(),
            |name| std::env::var(name).ok(),
        )
    }

    /// Detect for a session that paints to `output`: that stream must be a
    /// terminal. With [`tty_keys`](Policy::tty_keys), keys may come from the
    /// controlling terminal while standard input is a pipe
    /// (`ls | rich filter`).
    pub fn detect_for(&self, output: crate::session::Output) -> Result<(), Reason> {
        use std::io::IsTerminal;
        let stdin = std::io::stdin().is_terminal();
        if self.interactive == Some(false) {
            return Err(Reason::Requested);
        }
        if !stdin && !(self.tty_keys && crate::session::keys_available()) {
            return Err(if self.tty_keys {
                Reason::NoTerminal
            } else {
                Reason::StdinNotTerminal
            });
        }
        if !output.is_terminal() {
            return Err(match output {
                crate::session::Output::Stdout => Reason::StdoutNotTerminal,
                crate::session::Output::Stderr => Reason::StderrNotTerminal,
            });
        }
        self.decide(true, true, |name| std::env::var(name).ok())
    }

    /// The decision, from explicit inputs. `Ok` means interactive.
    pub fn decide(
        &self,
        stdin_terminal: bool,
        stdout_terminal: bool,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<(), Reason> {
        if self.interactive == Some(false) {
            return Err(Reason::Requested);
        }
        if !stdin_terminal {
            return Err(Reason::StdinNotTerminal);
        }
        if !stdout_terminal {
            return Err(Reason::StdoutNotTerminal);
        }
        if self.interactive == Some(true) {
            return Ok(());
        }
        if env("TERM").is_some_and(|term| term == "dumb") {
            return Err(Reason::DumbTerminal);
        }
        if env("CI")
            .is_some_and(|ci| !matches!(ci.to_ascii_lowercase().as_str(), "" | "0" | "false"))
        {
            return Err(Reason::Ci);
        }
        if env("RICH_A11Y").is_some_and(|value| screen_reader(&value)) {
            return Err(Reason::ScreenReader);
        }
        Ok(())
    }
}

/// Whether a `RICH_A11Y` value names a screen reader: its comma list has
/// `screen-reader`, case ignored, as rs-rich-ext's `AccessibilityPolicy`
/// reads it.
pub(crate) fn screen_reader(value: &str) -> bool {
    value
        .split(',')
        .any(|item| item.trim().eq_ignore_ascii_case("screen-reader"))
}

/// Why a component could not produce a value without a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotInteractive {
    /// The policy says to fail.
    Terminal(Reason),
    /// The policy asked for a default and the component has none.
    NoDefault(Reason),
    /// The component has no line-based form.
    NoPrompt,
    /// The line-based form got something it could not use.
    Invalid(String),
    /// Input ended before an answer and the component has no default.
    /// [`degrade`](crate::degrade) reports it as [`NotInteractive::NoDefault`]
    /// with the reason there is no terminal.
    Ended,
    /// Ctrl+C at a line prompt read without echo.
    /// [`degrade`](crate::degrade) reports it as
    /// [`Outcome::Interrupted`](crate::Outcome::Interrupted).
    Interrupted,
}

impl fmt::Display for NotInteractive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotInteractive::Terminal(reason) => write!(f, "not interactive: {reason}"),
            NotInteractive::NoDefault(reason) => {
                write!(f, "not interactive ({reason}) and no default value")
            }
            NotInteractive::NoPrompt => f.write_str("no line-based prompt for this component"),
            NotInteractive::Invalid(message) => f.write_str(message),
            NotInteractive::Ended => f.write_str("input ended without an answer"),
            NotInteractive::Interrupted => f.write_str("interrupted"),
        }
    }
}

impl std::error::Error for NotInteractive {}

/// Line-based input and output for a degraded component: plain text, no
/// control sequences.
///
/// Open: implement it to drive line prompts from somewhere other than the
/// process's standard streams (a test, a GUI). A new method comes with a
/// default body, in a minor.
pub trait LineIo {
    /// Write part of a prompt: a question, a list of choices, a hint.
    /// [`StdLineIo`] writes it to standard error, with terminal controls
    /// and invisible format characters shown as text.
    fn write(&mut self, text: &str);
    /// Write content that is the component's data rather than a question:
    /// a pager's document, a log view's rows. [`StdLineIo`] writes it to
    /// standard output (controls shown as text only when that is a
    /// terminal), so `run(Pager::new(…))` with standard output redirected
    /// puts the document where the redirect goes. The default writes it
    /// as [`write`](Self::write) does.
    fn output(&mut self, text: &str) {
        self.write(text);
    }
    /// One line without its line break, or `None` at end of input.
    fn read_line(&mut self) -> Option<String>;
    /// One line for a secret, typed without echo where there is echo to
    /// turn off: `Ok(Some(line))`, `Ok(None)` when the user backed out
    /// (Escape), [`NotInteractive::Ended`] at end of input and
    /// [`NotInteractive::Interrupted`] on Ctrl+C. The default reads a line
    /// as usual.
    fn read_secret(&mut self) -> Result<Option<String>, NotInteractive> {
        self.read_line().map(Some).ok_or(NotInteractive::Ended)
    }
    /// Write `prompt`, then read a secret as [`read_secret`](Self::read_secret)
    /// does. One that turns echo off does so before it writes, so nothing
    /// typed as soon as the prompt shows is echoed. The default writes,
    /// then reads.
    fn prompt_secret(&mut self, prompt: &str) -> Result<Option<String>, NotInteractive> {
        self.write(prompt);
        self.read_secret()
    }
}

/// A [`LineIo`] whose writes show terminal controls as text, as a view
/// paints them, line breaks kept: a prompt or header from the command line
/// cannot drive the terminal (a title, a cleared screen) without a full
/// session either. [`degrade`](crate::degrade) asks through it.
pub(crate) struct Shown<'a>(pub(crate) &'a mut dyn LineIo);

impl LineIo for Shown<'_> {
    fn write(&mut self, text: &str) {
        self.0.write(&shown(text));
    }

    /// Data is passed on as it is: the stream it goes to decides
    /// ([`StdLineIo::output`] shows controls only on a terminal).
    fn output(&mut self, text: &str) {
        self.0.output(text);
    }

    fn read_line(&mut self) -> Option<String> {
        self.0.read_line()
    }

    fn read_secret(&mut self) -> Result<Option<String>, NotInteractive> {
        self.0.read_secret()
    }

    fn prompt_secret(&mut self, prompt: &str) -> Result<Option<String>, NotInteractive> {
        self.0.prompt_secret(&shown(prompt))
    }
}

/// `text` with terminal controls and invisible format characters shown as
/// text, as a painted view shows them, line breaks kept.
pub(crate) fn shown(text: &str) -> std::borrow::Cow<'_, str> {
    if !text
        .chars()
        .any(|c| c != '\n' && crate::paint::visible(c).is_some())
    {
        return std::borrow::Cow::Borrowed(text);
    }
    text.chars()
        .map(|c| match c {
            '\n' => c,
            _ => crate::paint::visible(c).unwrap_or(c),
        })
        .collect::<String>()
        .into()
}

/// [`LineIo`] on the process: prompts to stderr (stdout may be the data a
/// script is capturing), data ([`LineIo::output`]) to stdout, answers from
/// stdin. What it writes to a terminal has terminal controls and invisible
/// format characters shown as text, so a label from outside (a file name,
/// a log line) cannot drive the terminal; data written to a file or a pipe
/// is left as it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdLineIo;

impl LineIo for StdLineIo {
    fn write(&mut self, text: &str) {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(shown(text).as_bytes());
        let _ = stderr.flush();
    }

    fn output(&mut self, text: &str) {
        let mut stdout = std::io::stdout().lock();
        let text = if stdout.is_terminal() {
            shown(text)
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.flush();
    }

    fn read_line(&mut self) -> Option<String> {
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches(['\n', '\r']).to_string()),
        }
    }

    /// With stdin a terminal (stdout redirected, say), read with echo off,
    /// as Python's `getpass` does: the terminal is in raw mode for the one
    /// line, and given back after it. Backspace and Ctrl+U edit; Escape
    /// backs out, Ctrl+D on an empty line ends the input and Ctrl+C
    /// interrupts. A terminating signal (SIGTERM, SIGHUP, SIGQUIT) while
    /// the line is read gives the terminal back before the process ends.
    /// From a pipe, read a line as usual.
    fn read_secret(&mut self) -> Result<Option<String>, NotInteractive> {
        self.prompt_secret("")
    }

    /// The prompt is written once echo is off, so a key typed as soon as
    /// it shows is not echoed either.
    fn prompt_secret(&mut self, prompt: &str) -> Result<Option<String>, NotInteractive> {
        if !std::io::stdin().is_terminal() {
            self.write(prompt);
            return self.read_line().map(Some).ok_or(NotInteractive::Ended);
        }
        let answer = read_hidden(|| self.write(prompt));
        // The Enter was not echoed either: end the prompt's line.
        self.write("\n");
        answer
    }
}

/// One line read in raw mode, so nothing typed is echoed; `shown` runs
/// once raw mode is on (it writes the prompt).
fn read_hidden(shown: impl FnOnce()) -> Result<Option<String>, NotInteractive> {
    #[cfg(target_arch = "wasm32")]
    use crate::crossterm_stub::translate;
    #[cfg(not(target_arch = "wasm32"))]
    use crate::event::translate;
    use crate::event::{Event, KeyCode};

    /// Raw mode off again on every way out, a panic and a terminating
    /// signal included.
    struct Raw;
    impl Drop for Raw {
        fn drop(&mut self) {
            crate::session::raw_line(false);
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }
    crate::session::raw_line(true);
    if crossterm::terminal::enable_raw_mode().is_err() {
        crate::session::raw_line(false);
        return Err(NotInteractive::Ended);
    }
    let _raw = Raw;
    shown();
    let mut line = String::new();
    loop {
        let event = crossterm::event::read().map_err(|_| NotInteractive::Ended)?;
        match translate(event, false) {
            Some(Event::Key(key)) => {
                let ctrl = key.modifiers.ctrl;
                match key.code {
                    KeyCode::Enter => return Ok(Some(line)),
                    KeyCode::Escape => return Ok(None),
                    KeyCode::Char('c') if ctrl => return Err(NotInteractive::Interrupted),
                    KeyCode::Char('d') if ctrl && line.is_empty() => {
                        return Err(NotInteractive::Ended);
                    }
                    KeyCode::Char('u') if ctrl => line.clear(),
                    KeyCode::Backspace => {
                        line.pop();
                    }
                    KeyCode::Char(c) if !ctrl => line.push(c),
                    _ => {}
                }
            }
            Some(Event::Paste(text)) => line.push_str(&crate::components::pasted(&text, "")),
            _ => {}
        }
    }
}

/// [`LineIo`] from a script, for tests: answers in order, prompts kept.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ScriptedLineIo {
    /// The answers still to give, in order.
    pub answers: std::collections::VecDeque<String>,
    /// Everything written, prompts and data.
    pub written: String,
    /// How many answers were read as secrets.
    pub secrets: usize,
}

impl ScriptedLineIo {
    /// Line I/O answering with `answers`, in order.
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(answers: I) -> ScriptedLineIo {
        ScriptedLineIo {
            answers: answers.into_iter().map(Into::into).collect(),
            written: String::new(),
            secrets: 0,
        }
    }
}

impl LineIo for ScriptedLineIo {
    fn write(&mut self, text: &str) {
        self.written.push_str(text);
    }

    fn read_line(&mut self) -> Option<String> {
        self.answers.pop_front()
    }

    fn read_secret(&mut self) -> Result<Option<String>, NotInteractive> {
        self.secrets += 1;
        self.read_line().map(Some).ok_or(NotInteractive::Ended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn decides_from_terminals_and_environment() {
        let auto = Policy::default();
        assert_eq!(auto.decide(true, true, env(&[])), Ok(()));
        assert_eq!(
            auto.decide(false, true, env(&[])),
            Err(Reason::StdinNotTerminal)
        );
        assert_eq!(
            auto.decide(true, false, env(&[])),
            Err(Reason::StdoutNotTerminal)
        );
        assert_eq!(
            auto.decide(true, true, env(&[("TERM", "dumb")])),
            Err(Reason::DumbTerminal)
        );
        assert_eq!(
            auto.decide(true, true, env(&[("CI", "true")])),
            Err(Reason::Ci)
        );
        assert_eq!(auto.decide(true, true, env(&[("CI", "false")])), Ok(()));
        assert_eq!(auto.decide(true, true, env(&[("CI", "")])), Ok(()));
        let forced = Policy {
            interactive: Some(true),
            ..Policy::default()
        };
        assert_eq!(forced.decide(true, true, env(&[("CI", "1")])), Ok(()));
        // Forcing cannot conjure a terminal.
        assert_eq!(
            forced.decide(false, true, env(&[])),
            Err(Reason::StdinNotTerminal)
        );
        let off = Policy {
            interactive: Some(false),
            ..Policy::default()
        };
        assert_eq!(off.decide(true, true, env(&[])), Err(Reason::Requested));
    }

    #[test]
    fn a_screen_reader_degrades_to_line_prompts() {
        let auto = Policy::default();
        for value in [
            "screen-reader",
            "compact, Screen-Reader",
            "screen-reader,ascii-symbols",
        ] {
            assert_eq!(
                auto.decide(true, true, env(&[("RICH_A11Y", value)])),
                Err(Reason::ScreenReader),
                "{value}"
            );
        }
        for value in ["", "reduced-motion", "screenreader-ish"] {
            assert_eq!(
                auto.decide(true, true, env(&[("RICH_A11Y", value)])),
                Ok(())
            );
        }
    }

    /// Line prompts on the process's streams show terminal controls and
    /// invisible format characters as text, line breaks kept.
    #[test]
    fn line_output_shows_controls_and_format_characters() {
        assert_eq!(shown("plain\nlines"), "plain\nlines");
        assert_eq!(
            shown("\x1b]0;title\x07a\u{202e}b\u{200b}c\u{ad}d"),
            "␛]0;title␇a\u{fffd}b\u{fffd}c-d"
        );
        // Joiners stay: emoji and scripts need them.
        assert_eq!(shown("👩\u{200d}💻"), "👩\u{200d}💻");
    }

    #[test]
    fn detect_for_honours_a_request_first_whatever_the_output() {
        let off = Policy {
            interactive: Some(false),
            tty_keys: true,
            ..Policy::default()
        };
        for output in [crate::Output::Stdout, crate::Output::Stderr] {
            assert_eq!(off.detect_for(output), Err(Reason::Requested));
        }
    }
}
