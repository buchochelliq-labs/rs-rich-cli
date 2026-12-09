//! Interactive prompts.
//!
//! Port of upstream `rich/prompt.py`: [`Prompt`] for free text, [`Confirm`] for
//! yes/no, and [`IntPrompt`]/[`FloatPrompt`] for numbers. Each renders a styled
//! question, reads a line, and re-asks until the answer validates.
//!
//! Reading is behind the [`InputSource`] trait so the whole loop — including the
//! re-ask path — is testable without a terminal. [`StdinInput`] is the default.

use std::io::BufRead;

use crate::console::Console;
use crate::text::Text;

/// Where a prompt reads its answers from. Upstream takes an optional `stream`
/// argument for the same purpose.
///
/// This trait is open: it is meant to be implemented outside core, by users
/// and plugins.
pub trait InputSource {
    /// Read one line, without its trailing newline. `None` means end of input.
    fn read_line(&mut self) -> std::io::Result<Option<String>>;

    /// Read one line without showing what is typed: a password, a token, a
    /// one-time code. Upstream's `password=True`, which reads with
    /// `getpass`. A source with no echo to hide (a file, a script) reads
    /// its next line, as this default does.
    fn read_hidden(&mut self) -> std::io::Result<Option<String>> {
        self.read_line()
    }
}

/// Reads from standard input — the default for [`Prompt::ask`].
#[derive(Debug)]
pub struct StdinInput;

impl InputSource for StdinInput {
    fn read_line(&mut self) -> std::io::Result<Option<String>> {
        let mut buffer = String::new();
        let read = std::io::stdin().lock().read_line(&mut buffer)?;
        if read == 0 {
            return Ok(None);
        }
        Ok(Some(buffer.trim_end_matches(['\r', '\n']).to_string()))
    }

    /// As `getpass.getpass`: from the terminal with echo off, then a newline
    /// on the terminal, since the Enter that ended the line was not shown.
    /// With no terminal to turn echo off on, it says the input may be
    /// echoed (on standard error, as `getpass` does) and reads standard
    /// input.
    fn read_hidden(&mut self) -> std::io::Result<Option<String>> {
        if let Some(line) = hidden::read_line()? {
            return Ok(line);
        }
        eprintln!("Warning: Password input may be echoed.");
        self.read_line()
    }
}

/// Reading a line with the terminal's echo off: `getpass`'s `unix_getpass`
/// (the controlling terminal, `/dev/tty`) and `win_getpass` (the console).
/// `Ok(None)` means there is no terminal whose echo can be turned off.
mod hidden {
    use std::io;

    /// `unix_getpass`: the controlling terminal (`/dev/tty`), read and
    /// written; failing that, standard input if it is a terminal, with the
    /// newline on standard error (getpass's `fd = sys.stdin.fileno()`,
    /// `stream = sys.stderr`). A process can have a terminal on its standard
    /// input and no controlling terminal (started under `setsid` with an
    /// inherited PTY), and its password is hidden too.
    #[cfg(unix)]
    pub(super) fn read_line() -> io::Result<Option<Option<String>>> {
        use std::io::{BufRead, Write};
        if let Ok(tty) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            && let Some(read) = quietly(&tty, || {
                let mut line = String::new();
                io::BufReader::new(&tty)
                    .read_line(&mut line)
                    .map(|n| (n, line))
            })
        {
            let _ = (&tty).write_all(b"\n").and_then(|()| (&tty).flush());
            return read.map(Some);
        }
        let stdin = io::stdin();
        if let Some(read) = quietly(&stdin, || {
            let mut line = String::new();
            stdin.lock().read_line(&mut line).map(|n| (n, line))
        }) {
            let mut err = io::stderr();
            let _ = err.write_all(b"\n").and_then(|()| err.flush());
            return read.map(Some);
        }
        Ok(None)
    }

    /// Runs `read` with `fd`'s echo off, and turns it back on whatever the
    /// read did, as getpass's `finally`. `None`: `fd` is not a terminal
    /// whose echo can be turned off (getpass's `termios.error`), and nothing
    /// was read.
    #[cfg(unix)]
    fn quietly(
        fd: impl rustix::fd::AsFd,
        read: impl FnOnce() -> io::Result<(usize, String)>,
    ) -> Option<io::Result<Option<String>>> {
        use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
        let saved = tcgetattr(&fd).ok()?;
        let mut quiet = saved.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        // `termios.TCSAFLUSH | TCSASOFT`, as getpass sets it.
        tcsetattr(&fd, OptionalActions::Flush, &quiet).ok()?;
        let read = read();
        let _ = tcsetattr(&fd, OptionalActions::Flush, &saved);
        Some(read.map(|(n, line)| match n {
            0 => None,
            _ => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }))
    }

    // Core denies `unsafe_code`; the console mode calls are Win32's only way
    // to turn echo off, which the maintainer took into core for #912.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    pub(super) fn read_line() -> io::Result<Option<Option<String>>> {
        use std::io::{BufRead, Write};
        use windows_sys::Win32::System::Console::{
            CONSOLE_MODE, ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
            SetConsoleMode,
        };
        // SAFETY: the standard input handle is the process's own; the mode
        // calls only read and set its console mode.
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        let mut saved: CONSOLE_MODE = 0;
        if unsafe { GetConsoleMode(handle, &mut saved) } == 0 {
            return Ok(None);
        }
        if unsafe { SetConsoleMode(handle, saved & !ENABLE_ECHO_INPUT) } == 0 {
            return Ok(None);
        }
        let mut line = String::new();
        let read = io::stdin().lock().read_line(&mut line);
        // SAFETY: as above.
        unsafe { SetConsoleMode(handle, saved) };
        // `win_getpass` ends with `msvcrt.putwch('\r')`, `putwch('\n')`.
        let mut err = io::stderr();
        let _ = err.write_all(b"\r\n").and_then(|()| err.flush());
        Ok(Some(match read? {
            0 => None,
            _ => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }))
    }

    #[cfg(not(any(unix, windows)))]
    pub(super) fn read_line() -> io::Result<Option<Option<String>>> {
        Ok(None)
    }
}

/// A canned list of answers. Handy for tests and for scripted runs.
#[derive(Debug)]
pub struct ScriptedInput {
    lines: std::vec::IntoIter<String>,
}

impl ScriptedInput {
    /// Answers read in turn from `lines`; once they run out, there are none
    /// (`read_line` returns `None`), as at the end of input.
    pub fn new(lines: impl IntoIterator<Item = impl Into<String>>) -> Self {
        ScriptedInput {
            lines: lines
                .into_iter()
                .map(Into::into)
                .collect::<Vec<_>>()
                .into_iter(),
        }
    }
}

impl InputSource for ScriptedInput {
    fn read_line(&mut self) -> std::io::Result<Option<String>> {
        Ok(self.lines.next())
    }
}

/// Why an answer was rejected. Carries the console markup upstream stores in
/// `validate_error_message` / `illegal_choice_message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidResponse(pub String);

/// The shared prompt behaviour: rendering the question and running the ask loop.
/// Port of `PromptBase`.
///
/// The type parameter is supplied by the concrete prompts below rather than by
/// generics, so each keeps a plain, obvious signature.
#[derive(Debug, Clone)]
struct PromptBase {
    prompt: String,
    suffix: String,
    choices: Option<Vec<String>>,
    show_default: bool,
    show_choices: bool,
    case_sensitive: bool,
    hidden: bool,
}

impl PromptBase {
    fn new(prompt: impl Into<String>, choices: Option<Vec<String>>) -> Self {
        PromptBase {
            prompt: prompt.into(),
            suffix: ": ".to_string(),
            choices,
            show_default: true,
            show_choices: true,
            case_sensitive: true,
            hidden: false,
        }
    }

    /// Build the question line: the prompt, then `[a/b/c]`, then `(default)`,
    /// then the suffix. Port of `PromptBase.make_prompt`.
    fn make_prompt(&self, console: &Console, default: Option<&str>) -> Text {
        // The prompt itself is markup, matching upstream's `Text.from_markup`
        // default for a `str` prompt.
        let mut text = console.build_text(&self.prompt);

        // The style *names* go on the spans, as upstream passes them
        // (`prompt.append(choices, "prompt.choices")`), so a console with a
        // custom theme restyles the question without the prompt knowing.
        if self.show_choices
            && let Some(choices) = &self.choices
        {
            text.append(" ", None);
            text.append(
                &format!("[{}]", choices.join("/")),
                Some("prompt.choices".into()),
            );
        }
        if self.show_default
            && let Some(default) = default
        {
            text.append(" ", None);
            text.append(&format!("({default})"), Some("prompt.default".into()));
        }
        text.append(&self.suffix, None);
        text
    }

    /// True when `value` is one of the choices (or there are no choices).
    /// Port of `PromptBase.check_choice`.
    fn check_choice(&self, value: &str) -> bool {
        let Some(choices) = &self.choices else {
            return true;
        };
        let value = value.trim();
        if self.case_sensitive {
            choices.iter().any(|choice| choice == value)
        } else {
            let value = value.to_lowercase();
            choices.iter().any(|choice| choice.to_lowercase() == value)
        }
    }

    /// The choice as originally spelled, for a case-insensitive match — upstream
    /// deliberately returns the canonical spelling, not what was typed.
    fn canonical_choice(&self, value: &str) -> Option<String> {
        let choices = self.choices.as_ref()?;
        if self.case_sensitive {
            return None;
        }
        let value = value.trim().to_lowercase();
        choices
            .iter()
            .find(|choice| choice.to_lowercase() == value)
            .cloned()
    }

    /// Write the question (no trailing newline) and read one line back.
    fn ask_once(
        &self,
        console: &Console,
        input: &mut dyn InputSource,
        default: Option<&str>,
    ) -> std::io::Result<Option<String>> {
        let prompt = self.make_prompt(console, default);
        // `PromptBase.get_input` → `console.input(prompt, password=…,
        // stream=…)`: the question goes through the console (`end=""`, so
        // the answer is typed on the same line), where capture and export
        // see it.
        if self.hidden {
            console.input_hidden_from(&prompt, input)
        } else {
            console.input_from(&prompt, input)
        }
    }

    /// Report a rejected answer. Port of `PromptBase.on_validate_error`.
    fn on_validate_error(&self, console: &Console, error: &InvalidResponse) {
        console.print_str(&error.0);
    }
}

/// Ask for a line of text. Port of `rich.prompt.Prompt`.
///
/// ```no_run
/// # use rich::{Console, prompt::Prompt};
/// let console = Console::new();
/// let name = Prompt::new("What is your name").ask(&console, Some("World")).unwrap();
/// ```
#[derive(Clone)]
pub struct Prompt {
    base: PromptBase,
    validate: Option<Validator>,
}

/// A prompt's own check of an answer: upstream's subclass that overrides
/// `process_response`.
type Validator = std::sync::Arc<dyn Fn(&str) -> Result<String, InvalidResponse> + Send + Sync>;

impl std::fmt::Debug for Prompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prompt")
            .field("base", &self.base)
            .field("validate", &self.validate.as_ref().map(|_| ".."))
            .finish()
    }
}

impl Prompt {
    /// A prompt asking `prompt` (console markup), with no choices and no default.
    pub fn new(prompt: impl Into<String>) -> Self {
        Prompt {
            base: PromptBase::new(prompt, None),
            validate: None,
        }
    }

    /// Read the answer without showing it as it is typed (upstream's
    /// `password=True`): see [`InputSource::read_hidden`].
    ///
    /// ```no_run
    /// # use rich::{Console, prompt::Prompt};
    /// let console = Console::new();
    /// let secret = Prompt::new("Password").hidden(true).ask(&console, None).unwrap();
    /// ```
    #[doc(alias = "password")]
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.base.hidden = hidden;
        self
    }

    /// Check each answer with `check`, as upstream does by subclassing
    /// `Prompt` and overriding `process_response`. `check` gets the answer
    /// trimmed, after the choices (if any) have accepted it, and returns
    /// the value to give back, or an [`InvalidResponse`] whose console
    /// markup is printed before the question is asked again.
    ///
    /// ```
    /// # use rich::{Console, prompt::{InvalidResponse, Prompt, ScriptedInput}};
    /// let console = Console::builder().width(40).build();
    /// let mut code = String::new();
    /// let shown = console.export_text(|console| {
    ///     code = Prompt::new("Code")
    ///         .validate(|s| match s.len() {
    ///             6 => Ok(s.to_uppercase()),
    ///             _ => Err(InvalidResponse("[prompt.invalid]Six characters, please".into())),
    ///         })
    ///         .ask_from(console, &mut ScriptedInput::new(["abc", "abc123"]), None)
    ///         .unwrap();
    /// });
    /// assert_eq!(code, "ABC123");
    /// assert_eq!(shown, "Code: Six characters, please\nCode: ");
    /// ```
    pub fn validate(
        mut self,
        check: impl Fn(&str) -> Result<String, InvalidResponse> + Send + Sync + 'static,
    ) -> Self {
        self.validate = Some(std::sync::Arc::new(check));
        self
    }

    /// Restrict answers to `choices`, shown as `[a/b/c]`.
    pub fn choices(mut self, choices: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.base.choices = Some(choices.into_iter().map(Into::into).collect());
        self
    }

    /// Match choices regardless of case, returning the choice as spelled in the
    /// list rather than as typed.
    pub fn case_sensitive(mut self, case_sensitive: bool) -> Self {
        self.base.case_sensitive = case_sensitive;
        self
    }

    /// Hide the `(default)` hint while still accepting an empty answer.
    pub fn show_default(mut self, show: bool) -> Self {
        self.base.show_default = show;
        self
    }

    /// Hide the `[a/b/c]` hint while still enforcing the choices.
    pub fn show_choices(mut self, show: bool) -> Self {
        self.base.show_choices = show;
        self
    }

    /// The rendered question, as [`ask`](Self::ask) would print it.
    pub fn make_prompt(&self, console: &Console, default: Option<&str>) -> Text {
        self.base.make_prompt(console, default)
    }

    /// Validate one answer. Port of `PromptBase.process_response`.
    pub fn process_response(&self, value: &str) -> Result<String, InvalidResponse> {
        let value = value.trim();
        if !self.base.check_choice(value) {
            return Err(InvalidResponse(
                "[prompt.invalid.choice]Please select one of the available options".to_string(),
            ));
        }
        let value = self
            .base
            .canonical_choice(value)
            .unwrap_or_else(|| value.to_string());
        match &self.validate {
            Some(check) => check(&value),
            None => Ok(value),
        }
    }

    /// Ask on standard input, re-asking until the answer validates.
    pub fn ask(&self, console: &Console, default: Option<&str>) -> std::io::Result<String> {
        self.ask_from(console, &mut StdinInput, default)
    }

    /// As [`ask`](Self::ask), reading from `input`. Port of `PromptBase.__call__`.
    ///
    /// An empty answer takes the default when there is one. Exhausted input does
    /// the same, rather than looping forever.
    pub fn ask_from(
        &self,
        console: &Console,
        input: &mut dyn InputSource,
        default: Option<&str>,
    ) -> std::io::Result<String> {
        loop {
            let Some(value) = self.base.ask_once(console, input, default)? else {
                return Ok(default.unwrap_or_default().to_string());
            };
            if value.is_empty()
                && let Some(default) = default
            {
                return Ok(default.to_string());
            }
            match self.process_response(&value) {
                Ok(value) => return Ok(value),
                Err(error) => self.base.on_validate_error(console, &error),
            }
        }
    }
}

/// Ask a yes/no question. Port of `rich.prompt.Confirm`.
#[derive(Debug, Clone)]
pub struct Confirm {
    base: PromptBase,
}

impl Confirm {
    /// A yes/no prompt asking `prompt` (console markup), with choices `y` and `n`.
    pub fn new(prompt: impl Into<String>) -> Self {
        Confirm {
            base: PromptBase::new(prompt, Some(vec!["y".to_string(), "n".to_string()])),
        }
    }

    /// Read the answer without echo, as [`Prompt::hidden`].
    #[doc(alias = "password")]
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.base.hidden = hidden;
        self
    }

    /// Show the default after the question (upstream `show_default`, on by
    /// default).
    pub fn show_default(mut self, show: bool) -> Self {
        self.base.show_default = show;
        self
    }

    /// Show the choices after the question (upstream `show_choices`, on by
    /// default).
    pub fn show_choices(mut self, show: bool) -> Self {
        self.base.show_choices = show;
        self
    }

    /// The rendered question. Unlike the other prompts the default renders as
    /// `(y)`/`(n)` rather than the value itself. Port of `Confirm.render_default`.
    pub fn make_prompt(&self, console: &Console, default: Option<bool>) -> Text {
        let rendered = default.map(|yes| if yes { "y" } else { "n" });
        self.base.make_prompt(console, rendered)
    }

    /// Port of `Confirm.process_response` — case-insensitive, and anything that
    /// is not a choice is rejected outright.
    pub fn process_response(&self, value: &str) -> Result<bool, InvalidResponse> {
        let value = value.trim().to_lowercase();
        match value.as_str() {
            "y" => Ok(true),
            "n" => Ok(false),
            _ => Err(InvalidResponse(
                "[prompt.invalid]Please enter Y or N".to_string(),
            )),
        }
    }

    /// Ask on standard input, re-asking until the answer is `y` or `n`.
    pub fn ask(&self, console: &Console, default: Option<bool>) -> std::io::Result<bool> {
        self.ask_from(console, &mut StdinInput, default)
    }

    /// Ask, reading answers from `input`, re-asking until the answer is `y` or
    /// `n`.
    pub fn ask_from(
        &self,
        console: &Console,
        input: &mut dyn InputSource,
        default: Option<bool>,
    ) -> std::io::Result<bool> {
        let rendered = default.map(|yes| if yes { "y" } else { "n" });
        loop {
            let Some(value) = self.base.ask_once(console, input, rendered)? else {
                return Ok(default.unwrap_or(false));
            };
            if value.is_empty()
                && let Some(default) = default
            {
                return Ok(default);
            }
            match self.process_response(&value) {
                Ok(value) => return Ok(value),
                Err(error) => self.base.on_validate_error(console, &error),
            }
        }
    }
}

/// Ask for a whole number. Port of `rich.prompt.IntPrompt`.
#[derive(Debug, Clone)]
pub struct IntPrompt {
    base: PromptBase,
}

/// Ask for a number. Port of `rich.prompt.FloatPrompt`.
#[derive(Debug, Clone)]
pub struct FloatPrompt {
    base: PromptBase,
}

/// Python's `str()` of a prompt's default value.
trait PyStr {
    fn py_str(self) -> String;
}

impl PyStr for i64 {
    fn py_str(self) -> String {
        self.to_string()
    }
}

impl PyStr for f64 {
    /// `str(1.0)` is `1.0` and `str(1e20)` is `1e+20`, where Rust writes
    /// `1` and `100000000000000000000`.
    fn py_str(self) -> String {
        crate::pyformat::float_repr(self)
    }
}

/// The text with the underscores Python's `int()` and `float()` allow (one
/// between two digits) removed, or `None` when one is misplaced.
fn without_digit_underscores(value: &str) -> Option<String> {
    if !value.contains('_') {
        return Some(value.to_string());
    }
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::with_capacity(value.len());
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            let before = index.checked_sub(1).map(|i| chars[i]);
            let after = chars.get(index + 1).copied();
            if !(before.is_some_and(|c| c.is_ascii_digit())
                && after.is_some_and(|c| c.is_ascii_digit()))
            {
                return None;
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

/// Generate the two numeric prompts, which differ only in their parse target and
/// their rejection message.
macro_rules! numeric_prompt {
    ($name:ident, $ty:ty, $message:expr) => {
        impl $name {
            /// A prompt asking `prompt` (console markup), with no default.
            pub fn new(prompt: impl Into<String>) -> Self {
                $name {
                    base: PromptBase::new(prompt, None),
                }
            }

            /// Show the default after the question (upstream `show_default`, on by
            /// default).
            pub fn show_default(mut self, show: bool) -> Self {
                self.base.show_default = show;
                self
            }

            /// Read the answer without echo, as [`Prompt::hidden`].
            #[doc(alias = "password")]
            pub fn hidden(mut self, hidden: bool) -> Self {
                self.base.hidden = hidden;
                self
            }

            /// The rendered question, as [`ask`](Self::ask) would print it.
            pub fn make_prompt(&self, console: &Console, default: Option<$ty>) -> Text {
                self.base
                    .make_prompt(console, default.map(PyStr::py_str).as_deref())
            }

            /// Parse one answer as Python's `int()` / `float()` would,
            /// rejecting anything that is not a number.
            pub fn process_response(&self, value: &str) -> Result<$ty, InvalidResponse> {
                without_digit_underscores(value.trim())
                    .and_then(|value| value.parse::<$ty>().ok())
                    .ok_or_else(|| InvalidResponse($message.to_string()))
            }

            /// Ask on standard input, re-asking until the answer is a number.
            pub fn ask(&self, console: &Console, default: Option<$ty>) -> std::io::Result<$ty> {
                self.ask_from(console, &mut StdinInput, default)
            }

            /// Ask, reading answers from `input`, re-asking until the answer is a
            /// number.
            pub fn ask_from(
                &self,
                console: &Console,
                input: &mut dyn InputSource,
                default: Option<$ty>,
            ) -> std::io::Result<$ty> {
                let rendered = default.map(PyStr::py_str);
                loop {
                    let Some(value) = self.base.ask_once(console, input, rendered.as_deref())?
                    else {
                        return Ok(default.unwrap_or_default());
                    };
                    if value.is_empty() {
                        if let Some(default) = default {
                            return Ok(default);
                        }
                    }
                    match self.process_response(&value) {
                        Ok(value) => return Ok(value),
                        Err(error) => self.base.on_validate_error(console, &error),
                    }
                }
            }
        }
    };
}

numeric_prompt!(
    IntPrompt,
    i64,
    "[prompt.invalid]Please enter a valid integer number"
);
numeric_prompt!(FloatPrompt, f64, "[prompt.invalid]Please enter a number");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorSystem;

    fn console() -> Console {
        Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(80)
            .no_color(false)
            .build()
    }

    #[test]
    fn empty_answer_takes_the_default() {
        let console = console();
        let mut input = ScriptedInput::new([""]);
        let answer = Prompt::new("Name")
            .ask_from(&console, &mut input, Some("World"))
            .unwrap();
        assert_eq!(answer, "World");
    }

    /// Exhausted input must not spin forever waiting for an answer.
    #[test]
    fn exhausted_input_falls_back_to_the_default() {
        let console = console();
        let mut input = ScriptedInput::new(Vec::<String>::new());
        let answer = Prompt::new("Name")
            .ask_from(&console, &mut input, Some("World"))
            .unwrap();
        assert_eq!(answer, "World");
    }

    /// A rejected answer is re-asked rather than returned.
    /// An input source that says which read each answer came from.
    struct Reads {
        answers: std::vec::IntoIter<&'static str>,
        hidden: Vec<bool>,
    }

    impl Reads {
        fn new(answers: Vec<&'static str>) -> Self {
            Reads {
                answers: answers.into_iter(),
                hidden: Vec::new(),
            }
        }
    }

    impl InputSource for Reads {
        fn read_line(&mut self) -> std::io::Result<Option<String>> {
            self.hidden.push(false);
            Ok(self.answers.next().map(str::to_string))
        }

        fn read_hidden(&mut self) -> std::io::Result<Option<String>> {
            self.hidden.push(true);
            Ok(self.answers.next().map(str::to_string))
        }
    }

    #[test]
    fn a_hidden_prompt_reads_every_answer_hidden() {
        let console = console();
        let mut input = Reads::new(vec!["9", "0000"]);
        let answer = Prompt::new("PIN")
            .choices(["1234", "0000"])
            .hidden(true)
            .ask_from(&console, &mut input, None)
            .unwrap();
        assert_eq!(answer, "0000");
        assert_eq!(input.hidden, [true, true]);
        // Without it, answers are read as typed lines.
        let mut input = Reads::new(vec!["x"]);
        Prompt::new("Name")
            .ask_from(&console, &mut input, None)
            .unwrap();
        assert_eq!(input.hidden, [false]);
        // And for the other prompts.
        let mut input = Reads::new(vec!["y", "4", "2.5"]);
        assert!(
            Confirm::new("Sure")
                .hidden(true)
                .ask_from(&console, &mut input, None)
                .unwrap()
        );
        assert_eq!(
            IntPrompt::new("N")
                .hidden(true)
                .ask_from(&console, &mut input, None)
                .unwrap(),
            4
        );
        assert_eq!(
            FloatPrompt::new("F")
                .hidden(true)
                .ask_from(&console, &mut input, None)
                .unwrap(),
            2.5
        );
        assert_eq!(input.hidden, [true, true, true]);
    }

    #[test]
    fn console_input_hidden_prints_the_prompt_and_reads_hidden() {
        let console = console();
        let mut input = Reads::new(vec!["s3cret"]);
        let mut read = None;
        let shown = console.export_text(|c| {
            read = c
                .input_hidden_from(&c.build_text("Token: "), &mut input)
                .unwrap();
        });
        assert_eq!(read.as_deref(), Some("s3cret"));
        assert_eq!(shown, "Token: ");
        assert_eq!(input.hidden, [true]);
    }

    #[test]
    fn validation_runs_after_the_choices_and_re_asks() {
        let console = console();
        let checked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = checked.clone();
        let prompt = Prompt::new("Pick")
            .choices(["Alpha", "Beta"])
            .case_sensitive(false)
            .validate(move |s| {
                seen.lock().unwrap().push(s.to_string());
                if s == "Alpha" {
                    Err(InvalidResponse("[prompt.invalid]Not that one".into()))
                } else {
                    Ok(format!("<{s}>"))
                }
            });
        let mut input = ScriptedInput::new(["gamma", " alpha ", "beta"]);
        let shown = console.export_text(|c| {
            assert_eq!(prompt.ask_from(c, &mut input, None).unwrap(), "<Beta>");
        });
        // `gamma` failed the choices and never reached the check; the check
        // saw the canonical, trimmed spellings.
        assert_eq!(*checked.lock().unwrap(), ["Alpha", "Beta"]);
        assert_eq!(shown.matches("Not that one").count(), 1);
        assert_eq!(
            shown
                .matches("Please select one of the available options")
                .count(),
            1
        );
        // A clone shares the check.
        assert_eq!(
            prompt.clone().process_response("beta"),
            Ok("<Beta>".to_string())
        );
    }

    #[test]
    fn invalid_choice_is_re_asked() {
        let console = console();
        let mut input = ScriptedInput::new(["maybe", "yes"]);
        let answer = Prompt::new("Pick")
            .choices(["yes", "no"])
            .ask_from(&console, &mut input, None)
            .unwrap();
        assert_eq!(answer, "yes");
    }

    /// A case-insensitive match returns the choice as spelled in the list, not
    /// as the user typed it — upstream is explicit about this.
    #[test]
    fn case_insensitive_returns_the_canonical_spelling() {
        let prompt = Prompt::new("Pick")
            .choices(["Yes", "No"])
            .case_sensitive(false);
        assert_eq!(prompt.process_response("yES").unwrap(), "Yes");
        // With case sensitivity on, the same answer is rejected.
        let strict = Prompt::new("Pick").choices(["Yes", "No"]);
        assert!(strict.process_response("yES").is_err());
    }

    #[test]
    fn confirm_reads_y_and_n() {
        let console = console();
        let confirm = Confirm::new("Sure");
        assert!(
            confirm
                .ask_from(&console, &mut ScriptedInput::new(["Y"]), None)
                .unwrap()
        );
        assert!(
            !confirm
                .ask_from(&console, &mut ScriptedInput::new(["n"]), None)
                .unwrap()
        );
        // Empty takes the default; a junk answer is re-asked.
        assert!(
            confirm
                .ask_from(&console, &mut ScriptedInput::new([""]), Some(true))
                .unwrap()
        );
        assert!(
            !confirm
                .ask_from(&console, &mut ScriptedInput::new(["what", "n"]), None)
                .unwrap()
        );
    }

    #[test]
    fn numeric_prompts_reject_non_numbers() {
        let int = IntPrompt::new("Age");
        assert_eq!(int.process_response(" 42 ").unwrap(), 42);
        assert_eq!(
            int.process_response("4.5").unwrap_err(),
            InvalidResponse("[prompt.invalid]Please enter a valid integer number".to_string())
        );

        let float = FloatPrompt::new("Ratio");
        assert!((float.process_response("1.5").unwrap() - 1.5).abs() < f64::EPSILON);
        assert_eq!(
            float.process_response("abc").unwrap_err(),
            InvalidResponse("[prompt.invalid]Please enter a number".to_string())
        );
    }

    /// `show_choices(false)` hides the hint but still enforces the choices.
    #[test]
    fn hidden_choices_are_still_enforced() {
        let console = console();
        let prompt = Prompt::new("Pick").choices(["a", "b"]).show_choices(false);
        assert!(!prompt.make_prompt(&console, None).plain().contains("[a/b]"));
        assert!(prompt.process_response("c").is_err());
    }

    #[test]
    fn numbers_parse_as_python_does() {
        // Captured from rich 15.0.0's `process_response` and `make_prompt`.
        let int = IntPrompt::new("q");
        let ints: Vec<Option<i64>> = ["1_000", " +5 ", "1__0", "_1", "1_", "0x10", "-0"]
            .iter()
            .map(|v| int.process_response(v).ok())
            .collect();
        assert_eq!(ints, [Some(1000), Some(5), None, None, None, None, Some(0)]);
        let float = FloatPrompt::new("q");
        let floats: Vec<Option<String>> = [
            "1_0.5",
            "inf",
            "-Infinity",
            ".5",
            "5.",
            "1e3",
            "1e1_0",
            "abc",
        ]
        .iter()
        .map(|v| {
            float
                .process_response(v)
                .ok()
                .map(crate::pyformat::float_repr)
        })
        .collect();
        let expected = [
            "10.5",
            "inf",
            "-inf",
            "0.5",
            "5.0",
            "1000.0",
            "10000000000.0",
        ];
        let expected: Vec<Option<String>> = expected
            .iter()
            .map(|v| Some(v.to_string()))
            .chain([None])
            .collect();
        assert_eq!(floats, expected);
        assert!(float.process_response("nan").unwrap().is_nan());
        let console = console();
        assert_eq!(float.make_prompt(&console, Some(1.0)).plain(), "q (1.0): ");
        assert_eq!(
            float.make_prompt(&console, Some(1e20)).plain(),
            "q (1e+20): "
        );
        let prompt = Prompt::new("q")
            .choices(["Ärger", "b"])
            .case_sensitive(false);
        assert_eq!(prompt.process_response("ärger").unwrap(), "Ärger");
    }
}
