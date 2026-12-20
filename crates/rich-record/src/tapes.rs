//! The tape format: one step per line.
//!
//! ```text
//! # A comment.
//! Set Size 100x28            # columns x rows (default 100x28; 2x2 to 500x200)
//! Set TypingDelay 40ms       # per character typed by `Type`
//! Set Timeout 15s            # default for `Wait`
//! Set Title "Watching files" # title of the window frame and the cast
//! Set WindowFrame off        # draw the window frame around stills and video (on)
//! Set Caption "Save to see"  # a line of text under stills, video and the page
//! Set KeyOverlay off         # show keys as they are pressed, in video (on)
//! Set Env NAME value         # extra environment for the shell and `Exec`
//! Set Shell zsh              # bash (default), zsh, fish or sh
//! Set Framerate 35           # video frames a second, 1 to 60 (12)
//! Set FontSize 12            # text size of video frames, in pixels (16)
//! Set KittyKeyboard on       # report the kitty keyboard protocol (off)
//! Set KeyRepeat 200ms 33ms   # a held key's autorepeat: delay and interval
//! Set Audio on               # record the program's sound (off; see crate::sound)
//! Write data.json '{"a": 1}' # create a file in the workspace (\n, \t escapes)
//! Exec "sed -i s/1/2/ data.json"   # run a command outside the terminal
//! Type "rich data.json"      # type into the shell, one character at a time
//! Enter  Tab  Space  Backspace  Escape  Up  Down  Left  Right
//! Home  End  PageUp  PageDown  Ctrl+C   # keys; an optional count repeats
//! Alt+Left  Ctrl+Shift+PageDown  Shift+F5 # with modifiers
//! KeyDown w  KeyUp w         # hold a key (or a character) down, let it go
//! Hold Up 2s                 # hold a key for a while, then let it go
//! Sleep 500ms
//! Wait "text"                # until the screen shows it, or has since the last
//!                            # step began (or /regex/ [timeout])
//! Screenshot name
//! Hide / Show                # steps between them are not recorded
//! Resize 80x24
//! Mask /\/tmp\/\S+/ "<tmp>"  # in text grids only: hide output that varies
//! Output gif png             # write only these (png svg cast gif apng mp4 html)
//! Output demo.html           # ... or name a file: cast, gif, apng, mp4 or html
//! ```
//!
//! A held key autorepeats while the steps after `KeyDown` run (the most
//! recently pressed one, as a keyboard repeats), and every key still held
//! is let go when the tape ends. What a press, repeat and release send
//! depends on the kitty keyboard flags the program pushed: see
//! [`crate::keyboard`]. A program hears of the protocol only with `Set
//! KittyKeyboard on`; otherwise it reads presses and repeats, as on a
//! terminal without it.
//!
//! This is the format of the first, Python tape runner (#598), extended with
//! presentation settings and `Output`; its tapes run under `rich record` as
//! they are.

use std::fmt;
use std::time::Duration;

use fancy_regex::{Expander, Regex, RegexBuilder};

use crate::keys::Press;

/// The tape-language version this recorder reads, as `major.minor`: it
/// follows the crate's own (0.1 for rs-rich-record 0.1.x). A tape that
/// says `Set TapeVersion` with a later one is refused before it runs.
pub const TAPE_VERSION: &str = "0.1";

/// [`TAPE_VERSION`] as numbers.
fn tape_version() -> (u64, u64) {
    parse_version(TAPE_VERSION).expect("TAPE_VERSION is major.minor")
}

/// `1.2` as (1, 2).
fn parse_version(text: &str) -> Option<(u64, u64)> {
    let (major, minor) = text.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(major) || !digits(minor) {
        return None;
    }
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Why a tape does not parse, and the line (from 1) it says so at.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParseError {
    /// The tape line, from 1.
    pub line: usize,
    /// What is wrong with it.
    pub kind: ParseErrorKind,
}

impl ParseError {
    fn new(line: usize, kind: ParseErrorKind) -> ParseError {
        ParseError { line, kind }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.kind)
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            ParseErrorKind::Pattern(error) => Some(error),
            _ => None,
        }
    }
}

/// What is wrong with a tape's line. Each value quoted is the tape's own
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// A quote that is not closed on its line.
    UnclosedQuote {
        /// `'` or `"`.
        quote: char,
    },
    /// A command or setting without an argument it needs.
    MissingArgument {
        /// The command (`Sleep`, `Set`, `KeyDown`, ...).
        command: String,
    },
    /// A command this recorder does not know: the tape may need a newer one.
    UnknownCommand {
        /// The command.
        name: String,
    },
    /// Not a duration (`500ms`, `2s`), or longer than [`MAX_DURATION`].
    BadDuration {
        /// The text given.
        value: String,
    },
    /// Not a size (`100x28`), or outside the sizes a tape may ask for.
    BadSize {
        /// The text given.
        value: String,
    },
    /// Neither `on` nor `off`.
    BadSwitch {
        /// The text given.
        value: String,
    },
    /// `Set Shell` with a shell this recorder does not run.
    UnknownShell {
        /// The text given.
        value: String,
    },
    /// `Set Framerate` outside [`FRAME_RATES`].
    BadFrameRate {
        /// The text given.
        value: String,
    },
    /// `Set FontSize` outside [`FONT_SIZES`].
    BadFontSize {
        /// The text given.
        value: String,
    },
    /// `Set KeyRepeat` with an interval of zero.
    ZeroKeyRepeat,
    /// A repeat count that is not a number above zero.
    BadCount {
        /// The text given.
        value: String,
    },
    /// A mouse step's cell that is not a column or row from 0.
    BadCell {
        /// The text given.
        value: String,
    },
    /// `KeyDown`, `KeyUp` or `Hold` with something that is not a key.
    BadKey {
        /// The command.
        command: String,
        /// The text given.
        name: String,
    },
    /// A screenshot name that is not letters, digits, `-` and `_`.
    BadScreenshotName {
        /// The name given.
        name: String,
    },
    /// A second `Screenshot` with a name an earlier one took.
    DuplicateScreenshot {
        /// The name.
        name: String,
        /// The line of the first.
        first: usize,
    },
    /// A `Write` path that would leave the workspace.
    BadWritePath {
        /// The path given.
        path: String,
    },
    /// `Output` with no format or file.
    EmptyOutput,
    /// `Output` naming a file of a per-screenshot format (PNG, SVG).
    OutputPerScreenshot {
        /// The word given.
        word: String,
    },
    /// An `Output` file that would leave the output directory.
    BadOutputPath {
        /// The word given.
        word: String,
    },
    /// `Mask` without one replacement after its pattern.
    MaskArguments,
    /// A `Wait` or `Mask` pattern that does not compile.
    Pattern(PatternError),
    /// `Set TapeVersion` that is not `major.minor`.
    BadTapeVersion {
        /// The text given.
        value: String,
    },
    /// `Set TapeVersion` later than this recorder reads ([`TAPE_VERSION`]).
    NewerTape {
        /// The version the tape asks for.
        wanted: String,
    },
}

impl fmt::Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let max = MAX_DURATION.as_secs();
        match self {
            ParseErrorKind::UnclosedQuote { quote: '\'' } => f.write_str("unclosed single quote"),
            ParseErrorKind::UnclosedQuote { .. } => f.write_str("unclosed double quote"),
            ParseErrorKind::MissingArgument { command } => write!(f, "{command} needs an argument"),
            ParseErrorKind::UnknownCommand { name } => write!(
                f,
                "unknown command {name}: this recorder reads tape version {TAPE_VERSION}, and \
                 the tape may need a newer one"
            ),
            ParseErrorKind::BadDuration { value } => {
                write!(
                    f,
                    "bad duration {value:?} (use 500ms or 2s, at most {max}s)"
                )
            }
            ParseErrorKind::BadSize { value } => write!(
                f,
                "bad size {value:?} (use 100x28: {MIN_COLUMNS} to {MAX_COLUMNS} columns, \
                 {MIN_ROWS} to {MAX_ROWS} rows)"
            ),
            ParseErrorKind::BadSwitch { value } => write!(f, "{value:?} must be on or off"),
            ParseErrorKind::UnknownShell { value } => {
                write!(f, "unknown shell {value:?} (use bash, zsh, fish or sh)")
            }
            ParseErrorKind::BadFrameRate { value } => {
                write!(f, "bad frame rate {value:?} (frames a second, 1 to 60)")
            }
            ParseErrorKind::BadFontSize { value } => {
                write!(f, "bad font size {value:?} (pixels, 4 to 64)")
            }
            ParseErrorKind::ZeroKeyRepeat => {
                f.write_str("KeyRepeat's interval must be more than 0")
            }
            ParseErrorKind::BadCount { value } => write!(f, "bad count {value:?}"),
            ParseErrorKind::BadCell { value } => {
                write!(f, "bad cell {value:?} (a column or row from 0)")
            }
            ParseErrorKind::BadKey { command, name } => write!(
                f,
                "{command} {name:?}: not a key (a name such as Up or Ctrl+C, or one character)"
            ),
            ParseErrorKind::BadScreenshotName { name } => {
                write!(
                    f,
                    "screenshot name {name:?} must be letters, digits, - or _"
                )
            }
            ParseErrorKind::DuplicateScreenshot { name, first } => write!(
                f,
                "screenshot {name} is taken twice (first at line {first}); name each one once"
            ),
            ParseErrorKind::BadWritePath { path } => write!(
                f,
                "Write path {path:?} must be relative and stay in the workspace (no ..)"
            ),
            ParseErrorKind::EmptyOutput => f.write_str("Output needs a format or a file"),
            ParseErrorKind::OutputPerScreenshot { word } => {
                let extension = std::path::Path::new(word)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                write!(
                    f,
                    "Output {word:?}: {extension} files are named by Screenshot; write `Output \
                     {extension}`"
                )
            }
            ParseErrorKind::BadOutputPath { word } => write!(
                f,
                "Output {word:?} must be relative and stay in the output directory (no ..)"
            ),
            ParseErrorKind::MaskArguments => f.write_str("Mask needs /regex/ and one replacement"),
            ParseErrorKind::Pattern(error) => error.fmt(f),
            ParseErrorKind::BadTapeVersion { value } => {
                write!(
                    f,
                    "bad tape version {value:?} (use major.minor, such as {TAPE_VERSION})"
                )
            }
            ParseErrorKind::NewerTape { wanted } => write!(
                f,
                "the tape needs tape version {wanted}; this recorder reads {TAPE_VERSION}: \
                 use a newer rich record"
            ),
        }
    }
}

/// Something in a tape this recorder passes over, or a run left out: the
/// tape still runs, and the caller says so.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Warning {
    /// `Set` with a setting this recorder does not know (a newer tape's):
    /// ignored.
    UnknownSetting {
        /// The tape line.
        line: usize,
        /// The setting.
        name: String,
    },
    /// An `Output` word that is neither a format nor a file ending in one
    /// (a newer tape's): skipped; the text grids are still written.
    UnknownOutput {
        /// The tape line.
        line: usize,
        /// The word.
        word: String,
    },
    /// A sound stream the program wrote that was skipped
    /// ([`crate::audio`]).
    SoundSkipped {
        /// The stream's file name.
        file: String,
        /// Why.
        problem: crate::sound::StreamProblem,
    },
    /// The sound would be longer than the recorder keeps
    /// ([`crate::audio::MAX_TRACK_SAMPLES`]): the recording has none.
    SoundTooLong,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let version = env!("CARGO_PKG_VERSION");
        match self {
            Warning::UnknownSetting { line, name } => write!(
                f,
                "line {line}: Set {name} is not a setting rs-rich-record {version} knows \
                 (tape version {TAPE_VERSION}); ignored"
            ),
            Warning::UnknownOutput { line, word } => write!(
                f,
                "line {line}: Output {:?} is neither a format (png, svg, cast, gif, apng, mp4 \
                 or html) nor a file ending in one; skipped",
                crate::text::visible(word)
            ),
            Warning::SoundSkipped { file, problem } => write!(
                f,
                "sound stream {} skipped: {problem}",
                crate::text::visible(file)
            ),
            Warning::SoundTooLong => write!(
                f,
                "the sound is longer than {} samples; the recording has none",
                crate::sound::MAX_TRACK_SAMPLES
            ),
        }
    }
}

/// A key `Type` cannot send as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Key {
    /// `Enter`.
    Enter,
    /// `Tab`.
    Tab,
    /// `Space`.
    Space,
    /// `Backspace`.
    Backspace,
    /// `Escape`.
    Escape,
    /// `Up`.
    Up,
    /// `Down`.
    Down,
    /// `Left`.
    Left,
    /// `Right`.
    Right,
    /// `Home`.
    Home,
    /// `End`.
    End,
    /// `PageUp`.
    PageUp,
    /// `PageDown`.
    PageDown,
    /// `Shift+Tab`.
    ShiftTab,
    /// `Delete`.
    Delete,
    /// `Insert`.
    Insert,
    /// A function key, `F1` to `F24`.
    F(u8),
    /// `Ctrl+` a letter or one of `@[\]^_`.
    Ctrl(char),
    /// `Alt+` a printable character: Esc, then the character, as terminals
    /// send it.
    Alt(char),
    /// A navigation or function key held with modifiers: `Shift+`, `Alt+`
    /// and `Ctrl+`, in any order, before `Left`, `PageDown`, `F5` and the
    /// like. `mods` is xterm's modifier parameter: 1, plus 1 for Shift, 2
    /// for Alt and 4 for Ctrl.
    Modified {
        /// The key.
        key: Modifiable,
        /// xterm's modifier parameter.
        mods: u8,
    },
}

/// A key that takes modifiers in xterm's `CSI 1 ; mods X` and
/// `CSI n ; mods ~` forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Modifiable {
    /// `Up`.
    Up,
    /// `Down`.
    Down,
    /// `Left`.
    Left,
    /// `Right`.
    Right,
    /// `Home`.
    Home,
    /// `End`.
    End,
    /// `PageUp`.
    PageUp,
    /// `PageDown`.
    PageDown,
    /// `Delete`.
    Delete,
    /// `Insert`.
    Insert,
    /// A function key, `F1` to `F24`.
    F(u8),
}

impl Modifiable {
    fn parse(name: &str) -> Option<Modifiable> {
        Some(match Key::parse_plain(name)? {
            Key::Up => Modifiable::Up,
            Key::Down => Modifiable::Down,
            Key::Left => Modifiable::Left,
            Key::Right => Modifiable::Right,
            Key::Home => Modifiable::Home,
            Key::End => Modifiable::End,
            Key::PageUp => Modifiable::PageUp,
            Key::PageDown => Modifiable::PageDown,
            Key::Delete => Modifiable::Delete,
            Key::Insert => Modifiable::Insert,
            Key::F(n) => Modifiable::F(n),
            _ => return None,
        })
    }

    /// The key without its modifiers.
    pub(crate) fn plain(self) -> Key {
        match self {
            Modifiable::Up => Key::Up,
            Modifiable::Down => Key::Down,
            Modifiable::Left => Key::Left,
            Modifiable::Right => Key::Right,
            Modifiable::Home => Key::Home,
            Modifiable::End => Key::End,
            Modifiable::PageUp => Key::PageUp,
            Modifiable::PageDown => Key::PageDown,
            Modifiable::Delete => Key::Delete,
            Modifiable::Insert => Key::Insert,
            Modifiable::F(n) => Key::F(n),
        }
    }

    fn bytes(self, mods: u8) -> String {
        let (number, last) = match self {
            Modifiable::Up => (1, 'A'),
            Modifiable::Down => (1, 'B'),
            Modifiable::Right => (1, 'C'),
            Modifiable::Left => (1, 'D'),
            Modifiable::Home => (1, 'H'),
            Modifiable::End => (1, 'F'),
            Modifiable::PageUp => (5, '~'),
            Modifiable::PageDown => (6, '~'),
            Modifiable::Delete => (3, '~'),
            Modifiable::Insert => (2, '~'),
            Modifiable::F(n @ 1..=4) => (1, char::from(b'P' + n - 1)),
            Modifiable::F(n @ 5..=20) => (u32::from(FUNCTION_CODES[usize::from(n - 5)]), '~'),
            Modifiable::F(n) => (57_363 + u32::from(n), 'u'),
        };
        format!("\x1b[{number};{mods}{last}")
    }
}

impl Key {
    /// A key's name in a tape: `Enter`, `F5`, `Ctrl+C`, `Alt+Left`.
    pub(crate) fn parse(name: &str) -> Option<Key> {
        if let Some(key) = Key::parse_plain(name) {
            return Some(key);
        }
        // Modifiers, in any order, each once.
        let (mut rest, mut mods) = (name, 0u8);
        loop {
            let (bit, after) = if let Some(after) = rest.strip_prefix("Shift+") {
                (1, after)
            } else if let Some(after) = rest.strip_prefix("Alt+") {
                (2, after)
            } else if let Some(after) = rest.strip_prefix("Ctrl+") {
                (4, after)
            } else {
                break;
            };
            if mods & bit != 0 {
                return None;
            }
            (rest, mods) = (after, mods | bit);
        }
        if mods == 0 {
            return None;
        }
        if let Some(key) = Modifiable::parse(rest) {
            return Some(Key::Modified {
                key,
                mods: mods + 1,
            });
        }
        let mut chars = rest.chars();
        let (c, more) = (chars.next()?, chars.next().is_some());
        match mods {
            2 if !more && !c.is_control() => Some(Key::Alt(c)),
            4 if !more && ('@'..='_').contains(&c.to_ascii_uppercase()) => {
                Some(Key::Ctrl(c.to_ascii_uppercase()))
            }
            _ => None,
        }
    }

    /// A key named without modifiers, and `Shift+Tab`.
    fn parse_plain(name: &str) -> Option<Key> {
        Some(match name {
            "Enter" => Key::Enter,
            "Tab" => Key::Tab,
            "Space" => Key::Space,
            "Backspace" => Key::Backspace,
            "Escape" => Key::Escape,
            "Up" => Key::Up,
            "Down" => Key::Down,
            "Left" => Key::Left,
            "Right" => Key::Right,
            "Home" => Key::Home,
            "End" => Key::End,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            "Shift+Tab" => Key::ShiftTab,
            "Delete" => Key::Delete,
            "Insert" => Key::Insert,
            _ => match name.strip_prefix('F')?.parse() {
                Ok(n @ 1..=24) => Key::F(n),
                _ => return None,
            },
        })
    }

    /// The bytes the key sends to the terminal.
    pub fn bytes(self) -> String {
        match self {
            Key::Enter => "\r".into(),
            Key::Tab => "\t".into(),
            Key::Space => " ".into(),
            Key::Backspace => "\x7f".into(),
            Key::Escape => "\x1b".into(),
            Key::Up => "\x1b[A".into(),
            Key::Down => "\x1b[B".into(),
            Key::Right => "\x1b[C".into(),
            Key::Left => "\x1b[D".into(),
            Key::Home => "\x1b[H".into(),
            Key::End => "\x1b[F".into(),
            Key::PageUp => "\x1b[5~".into(),
            Key::PageDown => "\x1b[6~".into(),
            Key::ShiftTab => "\x1b[Z".into(),
            Key::Delete => "\x1b[3~".into(),
            Key::Insert => "\x1b[2~".into(),
            Key::F(n) => function_key(n),
            Key::Ctrl(letter) => char::from(letter as u8 - b'@').to_string(),
            Key::Alt(c) => format!("\x1b{c}"),
            Key::Modified { key, mods } => key.bytes(mods),
        }
    }

    /// How the key overlay shows it.
    pub fn label(self) -> String {
        match self {
            Key::Enter => "⏎".into(),
            Key::Tab => "⇥".into(),
            Key::Space => "␣".into(),
            Key::Backspace => "⌫".into(),
            Key::Escape => "Esc".into(),
            Key::Up => "↑".into(),
            Key::Down => "↓".into(),
            Key::Right => "→".into(),
            Key::Left => "←".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PgUp".into(),
            Key::PageDown => "PgDn".into(),
            Key::ShiftTab => "⇤".into(),
            Key::Delete => "Del".into(),
            Key::Insert => "Ins".into(),
            Key::F(n) => format!("F{n}"),
            Key::Ctrl(letter) => format!("Ctrl+{letter}"),
            Key::Alt(c) => format!("Alt+{c}"),
            Key::Modified { key, mods } => {
                let mut label = String::new();
                for (bit, name) in [(4, "Ctrl+"), (2, "Alt+"), (1, "Shift+")] {
                    if (mods - 1) & bit != 0 {
                        label.push_str(name);
                    }
                }
                label + &key.plain().label()
            }
        }
    }
}

/// The numbers xterm sends F5 to F20 as, in `CSI n ~`.
const FUNCTION_CODES: [u8; 16] = [
    15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
];

/// The bytes of function key `n` (1 to 24). F1 to F20 are the sequences
/// xterm sends; F21 to F24 have none there, so they go as the kitty
/// keyboard protocol's codes, which an app reads once it has turned that
/// protocol on.
fn function_key(n: u8) -> String {
    match n {
        1..=4 => format!("\x1bO{}", char::from(b'P' + n - 1)),
        5..=20 => format!("\x1b[{}~", FUNCTION_CODES[usize::from(n - 5)]),
        _ => format!("\x1b[{}u", 57_363 + u32::from(n)),
    }
}

/// A mouse button a tape presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Button {
    /// The left button.
    Left,
    /// The middle button.
    Middle,
    /// The right button.
    Right,
}

impl Button {
    /// Its number in an SGR mouse report.
    fn code(self) -> u16 {
        match self {
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
        }
    }
}

/// What a mouse step does, at a cell (column, row, from 0 at the top left).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseAction {
    /// `Click`, `RightClick` or `MiddleClick`: a press and a release.
    Click(Button),
    /// `DoubleClick`: two left clicks in quick succession.
    DoubleClick,
    /// `Drag`: press the left button, move to `to` a cell at a time, release.
    Drag {
        /// The cell (column, row) it ends at.
        to: (u16, u16),
    },
    /// `ScrollUp` or `ScrollDown`: one turn of the wheel.
    Scroll {
        /// Up, or down.
        up: bool,
    },
    /// `MouseMove`: the pointer moves there with no button held.
    Move,
}

/// A mouse step: what, where, and how many times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Mouse {
    /// What it does.
    pub action: MouseAction,
    /// The cell (column, row), from 0 at the top left.
    pub at: (u16, u16),
    /// How many times.
    pub count: u32,
}

impl Mouse {
    /// `action` at the cell `at` (column, row), once.
    pub fn new(action: MouseAction, at: (u16, u16)) -> Mouse {
        Mouse {
            action,
            at,
            count: 1,
        }
    }

    /// Done `count` times (at least once).
    #[must_use]
    pub fn count(mut self, count: u32) -> Mouse {
        self.count = count.max(1);
        self
    }

    /// The reports to send, in order, as SGR mouse sequences (the format
    /// terminals use with mouse reporting on, and crossterm reads).
    pub fn reports(&self) -> Vec<String> {
        let sgr = |code: u16, (x, y): (u16, u16), press: bool| {
            format!(
                "\x1b[<{code};{};{}{}",
                u32::from(x) + 1,
                u32::from(y) + 1,
                if press { 'M' } else { 'm' }
            )
        };
        let click =
            |button: Button, at| vec![sgr(button.code(), at, true), sgr(button.code(), at, false)];
        match self.action {
            MouseAction::Click(button) => click(button, self.at),
            MouseAction::DoubleClick => {
                let mut reports = click(Button::Left, self.at);
                reports.extend(click(Button::Left, self.at));
                reports
            }
            MouseAction::Drag { to } => {
                let mut reports = vec![sgr(0, self.at, true)];
                let (mut x, mut y) = self.at;
                while (x, y) != to {
                    x = step_towards(x, to.0);
                    y = step_towards(y, to.1);
                    reports.push(sgr(32, (x, y), true));
                }
                reports.push(sgr(0, to, false));
                reports
            }
            MouseAction::Scroll { up } => vec![sgr(if up { 64 } else { 65 }, self.at, true)],
            MouseAction::Move => vec![sgr(35, self.at, true)],
        }
    }

    /// How the key overlay shows it.
    pub fn label(&self) -> String {
        let what = match self.action {
            MouseAction::Click(Button::Left) => "Click",
            MouseAction::Click(Button::Right) => "Right click",
            MouseAction::Click(Button::Middle) => "Middle click",
            MouseAction::DoubleClick => "Double click",
            MouseAction::Drag { .. } => "Drag",
            MouseAction::Scroll { up: true } => "Scroll ↑",
            MouseAction::Scroll { up: false } => "Scroll ↓",
            MouseAction::Move => "Move",
        };
        format!("🖱 {what}")
    }
}

fn step_towards(from: u16, to: u16) -> u16 {
    match from.cmp(&to) {
        std::cmp::Ordering::Less => from + 1,
        std::cmp::Ordering::Greater => from - 1,
        std::cmp::Ordering::Equal => from,
    }
}

/// An output format `rich record` can write. Text grids are always written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Format {
    /// A PNG per screenshot.
    Png,
    /// An SVG per screenshot.
    Svg,
    /// The asciinema cast.
    Cast,
    /// An animated GIF.
    Gif,
    /// An animated PNG, in full colour.
    Apng,
    /// Needs FFmpeg.
    Mp4,
    /// A self-contained page: a player and the screenshots.
    Html,
}

impl Format {
    /// Every format.
    pub const ALL: &'static [Format] = &[
        Format::Png,
        Format::Svg,
        Format::Cast,
        Format::Gif,
        Format::Apng,
        Format::Mp4,
        Format::Html,
    ];

    /// `png`, `svg`, `cast`, `gif`, `apng`, `mp4` or `html`.
    pub fn parse(name: &str) -> Option<Format> {
        Format::ALL
            .iter()
            .copied()
            .find(|format| format.extension() == name)
    }

    /// The file extension, which is also the name.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Svg => "svg",
            Format::Cast => "cast",
            Format::Gif => "gif",
            Format::Apng => "apng",
            Format::Mp4 => "mp4",
            Format::Html => "html",
        }
    }

    /// Whether one file holds the whole tape (so `Output` may name it), as
    /// opposed to one file per screenshot.
    pub fn per_tape(self) -> bool {
        !matches!(self, Format::Png | Format::Svg)
    }
}

/// One `Output` word: a format, and the file to write it to when the word
/// was a path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Output {
    /// The format.
    pub format: Format,
    /// Relative to the tape's output directory.
    pub path: Option<String>,
}

impl Output {
    /// `format`, at its usual name (`<stem>.<extension>`).
    pub fn new(format: Format) -> Output {
        Output { format, path: None }
    }

    /// `format`, written to `path` (relative to the output directory). An
    /// error for a per-screenshot format, or a path that would leave the
    /// directory.
    pub fn at(format: Format, path: impl Into<String>) -> Result<Output, ParseErrorKind> {
        let path = path.into();
        if !format.per_tape() {
            return Err(ParseErrorKind::OutputPerScreenshot { word: path });
        }
        if !write_path_allowed(&path) {
            return Err(ParseErrorKind::BadOutputPath { word: path });
        }
        Ok(Output {
            format,
            path: Some(path),
        })
    }
}

/// How much backtracking one match of a `Wait` or `Mask` pattern may take,
/// in steps: a pattern that needs more (lookaround or a backreference over
/// a long screen) is an error naming its line, not a hang. Raising it is a
/// minor change.
pub const BACKTRACK_LIMIT: usize = 1_000_000;

/// A `Wait` or `Mask` pattern that does not compile, or failed to match.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PatternError {
    /// It does not compile.
    Invalid {
        /// The pattern.
        pattern: String,
        /// Why, as the regex engine says.
        message: String,
    },
    /// Matching it took more than [`BACKTRACK_LIMIT`] steps.
    BacktrackLimit {
        /// The pattern.
        pattern: String,
    },
    /// A `Mask` replacement names a group the pattern does not have (write
    /// `$$` for a `$`).
    Replacement {
        /// The pattern.
        pattern: String,
        /// The replacement.
        replacement: String,
        /// Why, as the regex engine says.
        message: String,
    },
    /// Matching it failed another way.
    Failed {
        /// The pattern.
        pattern: String,
        /// Why, as the regex engine says.
        message: String,
    },
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatternError::Invalid { pattern, message } => {
                write!(f, "bad regex /{pattern}/: {message}")
            }
            PatternError::BacktrackLimit { pattern } => write!(
                f,
                "/{pattern}/ needed more than {BACKTRACK_LIMIT} backtracking steps to match; \
                 simplify it"
            ),
            PatternError::Replacement {
                pattern,
                replacement,
                message,
            } => write!(
                f,
                "the replacement {replacement:?} for /{pattern}/ names a group the pattern does \
                 not have ({message}); write $$ for a $"
            ),
            PatternError::Failed { pattern, message } => {
                write!(f, "/{pattern}/ failed to match: {message}")
            }
        }
    }
}

impl std::error::Error for PatternError {}

fn compile(pattern: &str) -> Result<Regex, PatternError> {
    RegexBuilder::new(pattern)
        .backtrack_limit(BACKTRACK_LIMIT)
        .build()
        .map_err(|error| PatternError::Invalid {
            pattern: pattern.to_string(),
            message: error.to_string(),
        })
}

fn run_error(regex: &Regex, error: fancy_regex::Error) -> PatternError {
    let pattern = regex.as_str().to_string();
    match error {
        fancy_regex::Error::RuntimeError(fancy_regex::RuntimeError::BacktrackLimitExceeded) => {
            PatternError::BacktrackLimit { pattern }
        }
        other => PatternError::Failed {
            pattern,
            message: other.to_string(),
        },
    }
}

/// What `Wait` waits for: text the screen contains, or a regular
/// expression it matches. The syntax is fancy-regex's (lookaround and
/// backreferences included), as of the version in use, with
/// [`BACKTRACK_LIMIT`].
///
/// ```
/// use rich_record::tape::Pattern;
///
/// let done = Pattern::regex(r"^(?![\s\S]*░)[\s\S]*done")?;
/// assert!(done.is_match("all done")?);
/// assert!(!done.is_match("░░ done")?);
/// assert!(Pattern::text("ok").is_match("ok?")?);
/// # Ok::<(), rich_record::tape::PatternError>(())
/// ```
#[derive(Clone)]
pub struct Pattern(Matcher);

#[derive(Clone)]
enum Matcher {
    Text(String),
    Regex(Regex),
}

impl Pattern {
    /// Text the screen contains.
    pub fn text(text: impl Into<String>) -> Pattern {
        Pattern(Matcher::Text(text.into()))
    }

    /// A regular expression the screen matches.
    pub fn regex(pattern: &str) -> Result<Pattern, PatternError> {
        compile(pattern).map(|regex| Pattern(Matcher::Regex(regex)))
    }

    /// The text, or the regular expression's source.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Matcher::Text(text) => text,
            Matcher::Regex(regex) => regex.as_str(),
        }
    }

    /// Whether it is a regular expression.
    pub fn is_regex(&self) -> bool {
        matches!(self.0, Matcher::Regex(_))
    }

    /// Whether `screen` has the text or matches; an error when the match
    /// needs more than [`BACKTRACK_LIMIT`] steps.
    pub fn is_match(&self, screen: &str) -> Result<bool, PatternError> {
        match &self.0 {
            Matcher::Text(text) => Ok(screen.contains(text.as_str())),
            Matcher::Regex(regex) => regex
                .is_match(screen)
                .map_err(|error| run_error(regex, error)),
        }
    }
}

impl fmt::Debug for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.is_regex() { "regex" } else { "text" };
        write!(f, "Pattern::{kind}({:?})", self.as_str())
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Pattern) -> bool {
        self.is_regex() == other.is_regex() && self.as_str() == other.as_str()
    }
}

impl Eq for Pattern {}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Matcher::Text(text) => write!(f, "{text:?}"),
            Matcher::Regex(regex) => write!(f, "/{}/", regex.as_str()),
        }
    }
}

/// A `Mask`: every match of a regular expression in a text grid replaced,
/// for output that differs on every run. Images and casts keep what was
/// recorded.
///
/// The replacement may name the pattern's groups: `$1` or `${1}` by number,
/// `$name` or `${name}` by name (a name runs as far as letters, digits and
/// `_` go, so write `${1}ms` where a letter follows), and `$$` is a `$`. A
/// reference to a group the pattern does not have is an error when the
/// mask is made, so `"$HOME"` cannot silently become nothing.
///
/// ```
/// use rich_record::tape::Mask;
///
/// let mask = Mask::new(r"(\d+)ms", "N${1}0ms $$")?;
/// assert_eq!(mask.apply("took 12ms")?, "took N120ms $");
/// assert!(Mask::new(r"\d+ms", "$HOME").is_err());
/// # Ok::<(), rich_record::tape::PatternError>(())
/// ```
#[derive(Clone)]
pub struct Mask {
    regex: Regex,
    replacement: String,
    line: usize,
}

impl Mask {
    /// A mask of `pattern` (fancy-regex syntax) with `replacement`; an
    /// error when the pattern does not compile or the replacement names a
    /// group the pattern does not have.
    pub fn new(pattern: &str, replacement: impl Into<String>) -> Result<Mask, PatternError> {
        let regex = compile(pattern)?;
        let replacement = replacement.into();
        Expander::default()
            .check(&replacement, &regex)
            .map_err(|error| PatternError::Replacement {
                pattern: pattern.to_string(),
                replacement: replacement.clone(),
                message: error.to_string(),
            })?;
        Ok(Mask {
            regex,
            replacement,
            line: 0,
        })
    }

    /// The pattern's source.
    pub fn pattern(&self) -> &str {
        self.regex.as_str()
    }

    /// What each match becomes.
    pub fn replacement(&self) -> &str {
        &self.replacement
    }

    /// The tape line it came from; 0 for a mask made with [`Mask::new`].
    pub fn line(&self) -> usize {
        self.line
    }

    /// `text` with every match replaced; an error when a match needs more
    /// than [`BACKTRACK_LIMIT`] steps.
    pub fn apply(&self, text: &str) -> Result<String, PatternError> {
        self.regex
            .try_replacen(text, 0, self.replacement.as_str())
            .map(std::borrow::Cow::into_owned)
            .map_err(|error| run_error(&self.regex, error))
    }
}

impl fmt::Debug for Mask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mask")
            .field("pattern", &self.pattern())
            .field("replacement", &self.replacement)
            .field("line", &self.line)
            .finish()
    }
}

impl PartialEq for Mask {
    fn eq(&self, other: &Mask) -> bool {
        (self.pattern(), &self.replacement, self.line)
            == (other.pattern(), &other.replacement, other.line)
    }
}

impl Eq for Mask {}

/// A `Paste` step's text: `\\n` is a line break, `\\t` a tab and `\\\\` a
/// backslash, so a paste of several lines fits on the tape's one line.
fn unescape_paste(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// One step of a tape.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// `Set TypingDelay`: the pause between typed characters.
    TypingDelay(Duration),
    /// `Set Timeout`: how long a `Wait` waits when it does not say.
    Timeout(Duration),
    /// `Type`: text typed, a character at a time.
    Type(String),
    /// `Paste`: text pasted at once: between the bracketed-paste marks
    /// when the program asked for them (mode 2004), else as it is.
    Paste(String),
    /// A key pressed, `count` times.
    Key {
        /// The key.
        key: Key,
        /// How many times.
        count: u32,
    },
    /// `Sleep`: wait.
    Sleep(Duration),
    /// `Wait`: until the screen shows the pattern.
    Wait {
        /// What to wait for.
        pattern: Pattern,
        /// How long, over the tape's `Set Timeout`.
        timeout: Option<Duration>,
    },
    /// `Screenshot`: a screenshot by this name.
    Screenshot(String),
    /// `Hide`: stop recording what the next steps show.
    Hide,
    /// `Show`: record again.
    Show,
    /// `Resize`: the terminal's new size.
    Resize {
        /// The width in columns.
        columns: u16,
        /// The height in rows.
        rows: u16,
    },
    /// `Write`: a file in the workspace.
    Write {
        /// Its path, relative to the workspace.
        path: String,
        /// Its contents.
        content: String,
    },
    /// `Exec`: a command run outside the terminal.
    Exec(String),
    /// A mouse step.
    Mouse(Mouse),
    /// `KeyDown`: press a key and hold it.
    KeyDown(Press),
    /// `KeyUp`: let a held key go.
    KeyUp(Press),
    /// `Hold`: press a key, hold it for a while, let it go.
    Hold {
        /// The key.
        key: Press,
        /// How long it is held.
        duration: Duration,
    },
}

/// The shell a tape runs in (`Set Shell`). Each starts without the user's
/// profile or rc files and with the same `❯` prompt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Shell {
    /// `bash`.
    #[default]
    Bash,
    /// `zsh`.
    Zsh,
    /// `fish`.
    Fish,
    /// `sh`.
    Sh,
}

impl Shell {
    /// The shell named `name`: `bash`, `zsh`, `fish` or `sh`.
    pub fn parse(name: &str) -> Option<Shell> {
        Some(match name {
            "bash" => Shell::Bash,
            "zsh" => Shell::Zsh,
            "fish" => Shell::Fish,
            "sh" => Shell::Sh,
            _ => return None,
        })
    }

    /// The program's name, looked up on `PATH`.
    pub fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
            Shell::Sh => "sh",
        }
    }
}

/// A parsed tape: its settings, and its steps with their line numbers.
///
/// ```
/// use rich_record::tape::{self, Step};
///
/// let tape = tape::parse("Set Size 80x20\nType \"ls\"\nEnter\nScreenshot listing\n")?;
/// assert_eq!((tape.columns, tape.rows), (80, 20));
/// assert_eq!(tape.screenshots(), ["listing"]);
/// assert!(matches!(&tape.steps[0], (2, Step::Type(text)) if text == "ls"));
/// # Ok::<(), rich_record::ParseError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Tape {
    /// `Set Size`: the width in columns.
    pub columns: u16,
    /// `Set Size`: the height in rows.
    pub rows: u16,
    /// `Set Title`, if the tape has one.
    pub title: Option<String>,
    /// `Set Shell`.
    pub shell: Shell,
    /// `Set Env`: variables set for the shell.
    pub env: Vec<(String, String)>,
    /// `Mask`: rewrites applied to text grids (what `--check` compares), for
    /// output that differs on every run: temporary paths, timings. Images
    /// and casts keep what was recorded.
    pub masks: Vec<Mask>,
    /// `Set WindowFrame`: `None` when the tape does not say.
    pub window_frame: Option<bool>,
    /// `Set Caption`.
    pub caption: Option<String>,
    /// `Set KeyOverlay`: `None` when the tape does not say.
    pub key_overlay: Option<bool>,
    /// `Output`, in order. `None` when the tape has no `Output`: every
    /// format but the APNG. `Some` of an empty list when every `Output`
    /// word was unknown: text grids only.
    pub outputs: Option<Vec<Output>>,
    /// `Set Framerate`: video frames a second.
    pub frame_rate: Option<f64>,
    /// `Set FontSize`: the text size of video frames, in pixels.
    pub font_size: Option<u16>,
    /// `Set KittyKeyboard`: report the kitty keyboard protocol to the
    /// program.
    pub kitty_keyboard: bool,
    /// `Set KeyRepeat`: how long a held key waits before it repeats, and
    /// how often it then does.
    pub key_repeat: Option<(Duration, Duration)>,
    /// `Set Audio`: record the program's sound ([`crate::audio`]).
    pub audio: bool,
    /// The steps, with their line numbers (0 for a step added in code).
    pub steps: Vec<(usize, Step)>,
    /// What the parser passed over: settings and `Output` words it does
    /// not know.
    pub warnings: Vec<Warning>,
}

impl Default for Tape {
    /// A tape of no steps, on a 100x28 terminal in bash.
    fn default() -> Tape {
        Tape {
            columns: 100,
            rows: 28,
            title: None,
            shell: Shell::default(),
            env: Vec::new(),
            masks: Vec::new(),
            window_frame: None,
            caption: None,
            key_overlay: None,
            outputs: None,
            frame_rate: None,
            font_size: None,
            kitty_keyboard: false,
            key_repeat: None,
            audio: false,
            steps: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

impl Tape {
    /// The terminal's size, `columns` x `rows` (within the limits, or
    /// [`crate::record::record`] refuses the tape).
    #[must_use]
    pub fn size(mut self, columns: u16, rows: u16) -> Tape {
        (self.columns, self.rows) = (columns, rows);
        self
    }

    /// The window's title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Tape {
        self.title = Some(title.into());
        self
    }

    /// The shell it runs in.
    #[must_use]
    pub fn shell(mut self, shell: Shell) -> Tape {
        self.shell = shell;
        self
    }

    /// Another variable for the shell's environment.
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Tape {
        self.env.push((name.into(), value.into()));
        self
    }

    /// Another mask for its text grids.
    #[must_use]
    pub fn mask(mut self, mask: Mask) -> Tape {
        self.masks.push(mask);
        self
    }

    /// Another output.
    #[must_use]
    pub fn output(mut self, output: Output) -> Tape {
        self.outputs.get_or_insert_with(Vec::new).push(output);
        self
    }

    /// Another step, after the others.
    #[must_use]
    pub fn step(mut self, step: Step) -> Tape {
        self.steps.push((0, step));
        self
    }

    /// The names of the screenshots the tape takes, in order.
    pub fn screenshots(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter_map(|(_, step)| match step {
                Step::Screenshot(name) => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// Apply masks in order.
pub(crate) fn apply_masks(masks: &[Mask], text: &str) -> Result<String, PatternError> {
    let mut text = text.to_string();
    for mask in masks {
        text = mask.apply(&text)?;
    }
    Ok(text)
}

/// The longest `Sleep`, `Wait` or `Timeout` a tape may ask for.
pub const MAX_DURATION: Duration = Duration::from_secs(3600);
/// The smallest terminal a tape may ask for: the emulator needs room for a
/// wide character.
pub const MIN_COLUMNS: u16 = 2;
/// The fewest rows a tape may ask for.
pub const MIN_ROWS: u16 = 2;
/// The largest terminal a tape may ask for (`Set Size`, `Resize`): its
/// screenshots and video frames are drawn in memory, and a 500x200 PNG
/// screenshot is already about 8500x7400 pixels.
pub const MAX_COLUMNS: u16 = 500;
/// The most rows a tape may ask for.
pub const MAX_ROWS: u16 = 200;
/// The frame rates a tape may ask for (`Set Framerate`).
pub const FRAME_RATES: std::ops::RangeInclusive<f64> = 1.0..=60.0;
/// The text sizes video frames may be drawn at (`Set FontSize`), in pixels.
pub const FONT_SIZES: std::ops::RangeInclusive<u16> = 4..=64;

/// `500ms` or `2s` (fractions allowed), at most [`MAX_DURATION`].
pub(crate) fn parse_duration(text: &str) -> Option<Duration> {
    let (number, scale) = if let Some(ms) = text.strip_suffix("ms") {
        (ms, 0.001)
    } else {
        (text.strip_suffix('s')?, 1.0)
    };
    let value: f64 = number.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Duration::try_from_secs_f64(value * scale)
        .ok()
        .filter(|duration| *duration <= MAX_DURATION)
}

/// `100x28`: from [`MIN_COLUMNS`]x[`MIN_ROWS`] to [`MAX_COLUMNS`]x[`MAX_ROWS`].
fn parse_size(text: &str) -> Option<(u16, u16)> {
    let (columns, rows) = text.split_once('x')?;
    let (columns, rows) = (columns.parse().ok()?, rows.parse().ok()?);
    size_allowed(columns, rows).then_some((columns, rows))
}

/// Whether a terminal of `columns` x `rows` is within the limits.
pub(crate) fn size_allowed(columns: u16, rows: u16) -> bool {
    (MIN_COLUMNS..=MAX_COLUMNS).contains(&columns) && (MIN_ROWS..=MAX_ROWS).contains(&rows)
}

/// Whether `name` may name a screenshot: letters, digits, `-` and `_`, so
/// its files stay in the output directory.
pub(crate) fn is_valid_screenshot_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether `Write` may create `path`: relative, and inside the workspace
/// (no `..`, no root or drive prefix).
pub(crate) fn write_path_allowed(path: &str) -> bool {
    use std::path::Component;
    !path.is_empty()
        && std::path::Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// `Write`'s escapes: `\n`, `\t`, `\\`, `\"` and `\'`. Anything else,
/// Unicode included, is kept as written.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(&c @ ('\\' | '"' | '\'')) => out.push(c),
            _ => {
                out.push('\\');
                continue;
            }
        }
        chars.next();
    }
    out
}

/// Split a line into words as a POSIX shell would (`shlex`): whitespace
/// separates, quotes group, `\` escapes outside single quotes, and `#`
/// starts a comment at the start of a word.
fn words(line: &str) -> Result<Vec<String>, ParseErrorKind> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '#' if !in_word => break,
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(ParseErrorKind::UnclosedQuote { quote: '\'' }),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        // In double quotes a backslash escapes only these.
                        Some('\\') => match chars.peek() {
                            Some(&c @ ('"' | '\\' | '$' | '`')) => {
                                word.push(c);
                                chars.next();
                            }
                            _ => word.push('\\'),
                        },
                        Some(c) => word.push(c),
                        None => return Err(ParseErrorKind::UnclosedQuote { quote: '"' }),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(c) = chars.next() {
                    word.push(c);
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// One `Output` word: a format name, or a relative path ending in a
/// per-tape format's extension. `None` for a word that is neither (a
/// newer tape's format): skipped, with a warning.
fn parse_output(word: &str) -> Result<Option<Output>, ParseErrorKind> {
    if let Some(format) = Format::parse(word) {
        return Ok(Some(Output::new(format)));
    }
    let Some(format) = std::path::Path::new(word)
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(Format::parse)
    else {
        return Ok(None);
    };
    Output::at(format, word).map(Some)
}

/// The regular expressions `parse` reads `Wait` and `Mask` lines with,
/// before word splitting: a pattern is kept whole, backslashes included,
/// and a `#` comment may follow it.
struct LineForms {
    wait: Regex,
    mask: Regex,
}

impl LineForms {
    fn new() -> LineForms {
        LineForms {
            wait: Regex::new(r"^Wait\s+/(.*)/(?:\s+([^\s#]\S*))?(?:\s+#.*)?$")
                .expect("valid regex"),
            mask: Regex::new(r"^Mask\s+/(.*)/\s+(.+)$").expect("valid regex"),
        }
    }
}

/// Parse a tape. The grammar, each command and setting, the defaults and
/// the limits are in [`docs/formats/tape.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/tape/); what this recorder passes over
/// is in [`Tape::warnings`].
pub fn parse(source: &str) -> Result<Tape, ParseError> {
    let mut tape = Tape::default();
    let forms = LineForms::new();
    // Each screenshot name, and the line that took it.
    let mut taken: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (index, line) in source.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let error = |kind: ParseErrorKind| ParseError::new(number, kind);
        // The forms are this crate's own, over at most one line: they meet
        // no backtracking limit.
        if let Ok(Some(captures)) = forms.mask.captures(trimmed) {
            let replacement = match words(&captures[2]).map_err(error)?.as_slice() {
                [one] => one.clone(),
                _ => return Err(error(ParseErrorKind::MaskArguments)),
            };
            let mut mask = Mask::new(&captures[1], replacement)
                .map_err(|e| error(ParseErrorKind::Pattern(e)))?;
            mask.line = number;
            tape.masks.push(mask);
            continue;
        }
        if let Ok(Some(captures)) = forms.wait.captures(trimmed) {
            let pattern =
                Pattern::regex(&captures[1]).map_err(|e| error(ParseErrorKind::Pattern(e)))?;
            let timeout = match captures.get(2) {
                Some(value) => Some(parse_duration(value.as_str()).ok_or_else(|| {
                    error(ParseErrorKind::BadDuration {
                        value: value.as_str().to_string(),
                    })
                })?),
                None => None,
            };
            tape.steps.push((number, Step::Wait { pattern, timeout }));
            continue;
        }
        let words = words(trimmed).map_err(error)?;
        let Some((command, args)) = words.split_first() else {
            // A line of only a comment after a word break, such as `"" #`.
            continue;
        };
        let arg = |index: usize| -> Result<&str, ParseError> {
            args.get(index).map(String::as_str).ok_or_else(|| {
                error(ParseErrorKind::MissingArgument {
                    command: command.clone(),
                })
            })
        };
        let duration = |text: &str| {
            parse_duration(text).ok_or_else(|| {
                error(ParseErrorKind::BadDuration {
                    value: text.to_string(),
                })
            })
        };
        let switch = |text: &str| match text {
            "on" | "true" => Ok(true),
            "off" | "false" => Ok(false),
            _ => Err(error(ParseErrorKind::BadSwitch {
                value: text.to_string(),
            })),
        };
        let size = |text: &str| {
            parse_size(text).ok_or_else(|| {
                error(ParseErrorKind::BadSize {
                    value: text.to_string(),
                })
            })
        };
        let count = |text: Option<&String>| -> Result<u32, ParseError> {
            match text {
                Some(text) => text.parse().ok().filter(|&n| n > 0).ok_or_else(|| {
                    error(ParseErrorKind::BadCount {
                        value: text.clone(),
                    })
                }),
                None => Ok(1),
            }
        };
        let step = match command.as_str() {
            "Set" => {
                let name = arg(0)?;
                let known = [
                    "Size",
                    "Title",
                    "Caption",
                    "WindowFrame",
                    "KeyOverlay",
                    "Audio",
                    "Shell",
                    "Env",
                    "Framerate",
                    "FontSize",
                    "KittyKeyboard",
                    "KeyRepeat",
                    "TypingDelay",
                    "Timeout",
                    "TapeVersion",
                ];
                if !known.contains(&name) {
                    tape.warnings.push(Warning::UnknownSetting {
                        line: number,
                        name: name.to_string(),
                    });
                    continue;
                }
                let value = arg(1)?;
                match name {
                    "Size" => {
                        (tape.columns, tape.rows) = size(value)?;
                        continue;
                    }
                    "Title" => {
                        tape.title = Some(value.to_string());
                        continue;
                    }
                    "Caption" => {
                        tape.caption = Some(value.to_string()).filter(|c| !c.is_empty());
                        continue;
                    }
                    "WindowFrame" => {
                        tape.window_frame = Some(switch(value)?);
                        continue;
                    }
                    "KeyOverlay" => {
                        tape.key_overlay = Some(switch(value)?);
                        continue;
                    }
                    "Audio" => {
                        tape.audio = switch(value)?;
                        continue;
                    }
                    "Shell" => {
                        tape.shell = Shell::parse(value).ok_or_else(|| {
                            error(ParseErrorKind::UnknownShell {
                                value: value.to_string(),
                            })
                        })?;
                        continue;
                    }
                    "Env" => {
                        let value = args.get(2).cloned().unwrap_or_default();
                        tape.env.push((args[1].clone(), value));
                        continue;
                    }
                    "Framerate" => {
                        tape.frame_rate = Some(
                            value
                                .parse::<f64>()
                                .ok()
                                .filter(|fps| FRAME_RATES.contains(fps))
                                .ok_or_else(|| {
                                    error(ParseErrorKind::BadFrameRate {
                                        value: value.to_string(),
                                    })
                                })?,
                        );
                        continue;
                    }
                    "FontSize" => {
                        tape.font_size = Some(
                            value
                                .parse::<u16>()
                                .ok()
                                .filter(|size| FONT_SIZES.contains(size))
                                .ok_or_else(|| {
                                    error(ParseErrorKind::BadFontSize {
                                        value: value.to_string(),
                                    })
                                })?,
                        );
                        continue;
                    }
                    "KittyKeyboard" => {
                        tape.kitty_keyboard = switch(value)?;
                        continue;
                    }
                    "KeyRepeat" => {
                        let interval = duration(arg(2)?)?;
                        if interval.is_zero() {
                            return Err(error(ParseErrorKind::ZeroKeyRepeat));
                        }
                        tape.key_repeat = Some((duration(value)?, interval));
                        continue;
                    }
                    "TapeVersion" => {
                        let wanted = parse_version(value).ok_or_else(|| {
                            error(ParseErrorKind::BadTapeVersion {
                                value: value.to_string(),
                            })
                        })?;
                        let ours = tape_version();
                        if wanted.0 != ours.0 || wanted.1 > ours.1 {
                            return Err(error(ParseErrorKind::NewerTape {
                                wanted: value.to_string(),
                            }));
                        }
                        continue;
                    }
                    "TypingDelay" => Step::TypingDelay(duration(value)?),
                    _ => Step::Timeout(duration(value)?),
                }
            }
            "Type" => Step::Type(args.join(" ")),
            "Paste" => Step::Paste(unescape_paste(&args.join(" "))),
            "Sleep" => Step::Sleep(duration(arg(0)?)?),
            "Wait" => Step::Wait {
                pattern: Pattern::text(arg(0)?),
                timeout: args.get(1).map(|t| duration(t)).transpose()?,
            },
            "Screenshot" => {
                let name = arg(0)?;
                if !is_valid_screenshot_name(name) {
                    return Err(error(ParseErrorKind::BadScreenshotName {
                        name: name.to_string(),
                    }));
                }
                if let Some(&first) = taken.get(name) {
                    return Err(error(ParseErrorKind::DuplicateScreenshot {
                        name: name.to_string(),
                        first,
                    }));
                }
                taken.insert(name.to_string(), number);
                Step::Screenshot(name.to_string())
            }
            "Hide" => Step::Hide,
            "Show" => Step::Show,
            "Resize" => {
                let (columns, rows) = size(arg(0)?)?;
                Step::Resize { columns, rows }
            }
            "Write" => {
                let path = arg(0)?;
                if !write_path_allowed(path) {
                    return Err(error(ParseErrorKind::BadWritePath {
                        path: path.to_string(),
                    }));
                }
                Step::Write {
                    path: path.to_string(),
                    content: unescape(arg(1)?),
                }
            }
            "Exec" => Step::Exec(arg(0)?.to_string()),
            "Output" => {
                if args.is_empty() {
                    return Err(error(ParseErrorKind::EmptyOutput));
                }
                // An `Output` of unknown words still chooses: text grids
                // only, not the default formats.
                tape.outputs.get_or_insert_with(Vec::new);
                for word in args {
                    match parse_output(word).map_err(error)? {
                        Some(output) => tape.outputs.get_or_insert_with(Vec::new).push(output),
                        None => tape.warnings.push(Warning::UnknownOutput {
                            line: number,
                            word: word.clone(),
                        }),
                    }
                }
                continue;
            }
            "KeyDown" | "KeyUp" | "Hold" => {
                let name = arg(0)?;
                let key = Press::parse(name).ok_or_else(|| {
                    error(ParseErrorKind::BadKey {
                        command: command.clone(),
                        name: name.to_string(),
                    })
                })?;
                match command.as_str() {
                    "KeyDown" => Step::KeyDown(key),
                    "KeyUp" => Step::KeyUp(key),
                    _ => Step::Hold {
                        key,
                        duration: duration(arg(1)?)?,
                    },
                }
            }
            "Click" | "RightClick" | "MiddleClick" | "DoubleClick" | "Drag" | "ScrollUp"
            | "ScrollDown" | "MouseMove" => {
                let cell = |at: usize| -> Result<u16, ParseError> {
                    let text = arg(at)?;
                    // SGR counts from 1, so the largest cell is one less
                    // than the largest number it carries.
                    text.parse().ok().filter(|&n| n < u16::MAX).ok_or_else(|| {
                        error(ParseErrorKind::BadCell {
                            value: text.to_string(),
                        })
                    })
                };
                let at = (cell(0)?, cell(1)?);
                let (action, extra) = match command.as_str() {
                    "Click" => (MouseAction::Click(Button::Left), 2),
                    "RightClick" => (MouseAction::Click(Button::Right), 2),
                    "MiddleClick" => (MouseAction::Click(Button::Middle), 2),
                    "DoubleClick" => (MouseAction::DoubleClick, 2),
                    "Drag" => (
                        MouseAction::Drag {
                            to: (cell(2)?, cell(3)?),
                        },
                        4,
                    ),
                    "ScrollUp" => (MouseAction::Scroll { up: true }, 2),
                    "ScrollDown" => (MouseAction::Scroll { up: false }, 2),
                    _ => (MouseAction::Move, 2),
                };
                Step::Mouse(Mouse {
                    action,
                    at,
                    count: count(args.get(extra))?,
                })
            }
            name => match Key::parse(name) {
                Some(key) => Step::Key {
                    key,
                    count: count(args.first())?,
                },
                None => {
                    return Err(error(ParseErrorKind::UnknownCommand {
                        name: name.to_string(),
                    }));
                }
            },
        };
        tape.steps.push((number, step));
    }
    Ok(tape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_mouse_and_more_keys() {
        let tape = parse(
            "Click 3 1\nRightClick 0 0\nDoubleClick 5 2\nDrag 1 1 3 2\nScrollDown 4 4 3\n\
             MouseMove 9 9\nF1\nF13\nF24\nShift+Tab\nAlt+x\nDelete\n",
        )
        .unwrap();
        let mouse = |i: usize| match tape.steps[i].1 {
            Step::Mouse(mouse) => mouse,
            ref other => panic!("{other:?}"),
        };
        // Cells count from 0; SGR reports from 1.
        assert_eq!(mouse(0).reports(), ["\x1b[<0;4;2M", "\x1b[<0;4;2m"]);
        assert_eq!(mouse(1).reports()[0], "\x1b[<2;1;1M");
        assert_eq!(mouse(2).reports().len(), 4);
        // A drag moves a cell at a time, with the button held.
        assert_eq!(
            mouse(3).reports(),
            [
                "\x1b[<0;2;2M",
                "\x1b[<32;3;3M",
                "\x1b[<32;4;3M",
                "\x1b[<0;4;3m"
            ]
        );
        assert_eq!(mouse(4).count, 3);
        assert_eq!(mouse(4).reports(), ["\x1b[<65;5;5M"]);
        assert_eq!(mouse(5).reports(), ["\x1b[<35;10;10M"]);
        let key = |i: usize| match tape.steps[i].1 {
            Step::Key { key, .. } => key.bytes(),
            ref other => panic!("{other:?}"),
        };
        assert_eq!(key(6), "\x1bOP");
        assert_eq!(key(7), "\x1b[25~");
        assert_eq!(key(8), "\x1b[57387u");
        assert_eq!(key(9), "\x1b[Z");
        assert_eq!(key(10), "\x1bx");
        assert_eq!(key(11), "\x1b[3~");
        assert!(parse("F25\n").is_err());
        assert!(parse("Click 65535 0\n").is_err());
        assert_eq!(
            Mouse {
                action: MouseAction::Click(Button::Left),
                at: (65_534, 0),
                count: 1
            }
            .reports()[0],
            "\x1b[<0;65535;1M"
        );
        assert!(parse("Click 3\n").is_err());
        assert!(parse("Drag 1 1 2\n").is_err());
    }

    #[test]
    fn modifiers_go_on_navigation_and_function_keys() {
        let key = |name: &str| match parse(&format!("{name}\n")).unwrap().steps[0].1 {
            Step::Key { key, .. } => key,
            ref other => panic!("{other:?}"),
        };
        assert_eq!(key("Alt+Left").bytes(), "\x1b[1;3D");
        assert_eq!(key("Shift+Left").bytes(), "\x1b[1;2D");
        assert_eq!(key("Ctrl+PageDown").bytes(), "\x1b[6;5~");
        assert_eq!(key("Shift+Ctrl+PageDown"), key("Ctrl+Shift+PageDown"));
        assert_eq!(key("Ctrl+Shift+PageDown").bytes(), "\x1b[6;6~");
        assert_eq!(key("Shift+F1").bytes(), "\x1b[1;2P");
        assert_eq!(key("Ctrl+F5").bytes(), "\x1b[15;5~");
        assert_eq!(key("Alt+F24").bytes(), "\x1b[57387;3u");
        assert_eq!(key("Ctrl+Alt+Home").label(), "Ctrl+Alt+Home");
        // The older forms still parse as they did.
        assert_eq!(key("Shift+Tab"), Key::ShiftTab);
        assert_eq!(key("Alt+x"), Key::Alt('x'));
        assert_eq!(key("Ctrl+c"), Key::Ctrl('C'));
        for bad in [
            "Alt+Alt+Left",
            "Ctrl+Tab",
            "Shift+x",
            "Ctrl+Alt+x",
            "Alt+",
            "Meta+Left",
        ] {
            assert!(parse(&format!("{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_every_step() {
        let tape = parse(
            "# demo\nSet Size 80x20\nSet Title \"A demo\"\nSet Env PAGER less\n\
             Write a.txt \"caf\u{e9}\\n\"\nExec \"echo hi > b\"\nType \"rich a.txt\"\n\
             Enter\nDown 3\nCtrl+C\nSleep 500ms\nWait \"done\" 2s\nWait /x\\s+y/ 3s\n\
             Screenshot shot-1\nHide\nShow\nResize 40x10\nSet TypingDelay 10ms\n",
        )
        .unwrap();
        assert_eq!((tape.columns, tape.rows), (80, 20));
        assert_eq!(tape.title.as_deref(), Some("A demo"));
        assert_eq!(tape.env, [("PAGER".to_string(), "less".to_string())]);
        assert_eq!(tape.screenshots(), ["shot-1"]);
        assert!(matches!(&tape.steps[0].1, Step::Write { content, .. } if content == "café\n"));
        assert!(matches!(
            tape.steps[4].1,
            Step::Key {
                key: Key::Down,
                count: 3
            }
        ));
        assert!(matches!(
            tape.steps[5].1,
            Step::Key {
                key: Key::Ctrl('C'),
                ..
            }
        ));
        match &tape.steps[8].1 {
            Step::Wait { pattern, timeout } => {
                assert!(pattern.is_match("a x  y b").unwrap());
                assert_eq!(*timeout, Some(Duration::from_secs(3)));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(tape.steps[8].0, 13);
    }

    #[test]
    fn masks_rewrite_text() {
        let tape =
            parse("Mask /\\/tmp\\/\\S+/ \"<tmp>\"\nMask /\\d+ms/ \"Nms\" # timings\n").unwrap();
        assert_eq!(tape.masks.len(), 2);
        assert_eq!(tape.masks[1].line(), 2);
        assert_eq!(
            apply_masks(&tape.masks, "at /tmp/x1/a.toml in 12ms").unwrap(),
            "at <tmp> in Nms"
        );
        assert!(parse("Mask /x/").is_err());
        // A replacement names the pattern's groups; `$$` is a `$`.
        let tape = parse("Mask /(?<k>HOME)=(?<v>\\S+)/ \"$k=$$${v}\"\n").unwrap();
        assert_eq!(
            apply_masks(&tape.masks, "HOME=/root").unwrap(),
            "HOME=$/root"
        );
        let tape = parse("Mask /(\\d+) (s)/ \"${1}0$2\"\n").unwrap();
        assert_eq!(apply_masks(&tape.masks, "took 3 s").unwrap(), "took 30s");
        // A group the pattern does not have is an error, not nothing.
        let error = parse("\nMask /HOME=\\S+/ \"HOME=$HOME\"\n").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(
            matches!(
                error.kind,
                ParseErrorKind::Pattern(PatternError::Replacement { .. })
            ),
            "{error}"
        );
        assert!(error.to_string().contains("$$"), "{error}");
    }

    #[test]
    fn a_pattern_past_the_backtracking_limit_is_an_error() {
        let text = "a".repeat(40);
        let tape = parse("Mask /(a*)*\\1b/ \"x\"\nWait /(a*)*\\1b/\n").unwrap();
        let error = apply_masks(&tape.masks, &text).unwrap_err();
        assert!(
            matches!(error, PatternError::BacktrackLimit { ref pattern } if pattern == "(a*)*\\1b"),
            "{error:?}"
        );
        assert!(error.to_string().contains("backtracking"), "{error}");
        match &tape.steps[0].1 {
            Step::Wait { pattern, .. } => {
                assert!(matches!(
                    pattern.is_match(&text),
                    Err(PatternError::BacktrackLimit { .. })
                ));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_comment_may_follow_a_wait_pattern() {
        let tape = parse("Wait /x\\d/ # the prompt\nWait /y/ 3s # later\n").unwrap();
        let waits: Vec<(String, bool, Option<Duration>)> = tape
            .steps
            .iter()
            .map(|(_, step)| match step {
                Step::Wait { pattern, timeout } => {
                    (pattern.as_str().to_string(), pattern.is_regex(), *timeout)
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            waits,
            [
                ("x\\d".to_string(), true, None),
                ("y".to_string(), true, Some(Duration::from_secs(3)))
            ]
        );
    }

    #[test]
    fn a_screenshot_name_is_taken_once() {
        let error = parse("Screenshot a\nScreenshot b\nScreenshot a\n").unwrap_err();
        assert_eq!(error.line, 3);
        assert_eq!(
            error.kind,
            ParseErrorKind::DuplicateScreenshot {
                name: "a".into(),
                first: 1
            }
        );
    }

    #[test]
    fn newer_tapes_are_told_apart() {
        // An unknown setting is passed over, with a warning.
        let tape = parse("Set Sparkles on\nSet Size 10x5\nType x\n").unwrap();
        assert_eq!(
            tape.warnings,
            [Warning::UnknownSetting {
                line: 1,
                name: "Sparkles".into()
            }]
        );
        assert_eq!(tape.columns, 10);
        // An unknown Output word is skipped; the rest are kept.
        let tape = parse("Output webm gif\n").unwrap();
        assert_eq!(
            tape.outputs.as_deref(),
            Some(&[Output::new(Format::Gif)][..])
        );
        assert!(matches!(&tape.warnings[0], Warning::UnknownOutput { word, .. } if word == "webm"));
        // An `Output` of unknown words alone still chooses: no formats, not
        // the default ones.
        let tape = parse("Output webm\n").unwrap();
        assert_eq!(tape.outputs.as_deref(), Some(&[][..]));
        assert_eq!(parse("Type x\n").unwrap().outputs, None);
        // An unknown command is an error that says a newer recorder may know it.
        let error = parse("Frobnicate\n").unwrap_err();
        assert!(error.to_string().contains("newer"), "{error}");
        // A tape may say which version it needs.
        assert!(parse(&format!("Set TapeVersion {TAPE_VERSION}\n")).is_ok());
        assert!(parse("Set TapeVersion 0.0\n").is_ok());
        let error = parse("Set TapeVersion 0.99\n").unwrap_err();
        assert_eq!(
            error.kind,
            ParseErrorKind::NewerTape {
                wanted: "0.99".into()
            }
        );
        assert!(matches!(
            parse("Set TapeVersion soon\n").unwrap_err().kind,
            ParseErrorKind::BadTapeVersion { .. }
        ));
        // The tape-language version follows the crate's minor.
        let version = env!("CARGO_PKG_VERSION");
        assert!(
            version.starts_with(&format!("{TAPE_VERSION}.")),
            "{version}"
        );
    }

    #[test]
    fn reports_the_failing_line() {
        let error = parse("Type \"ok\"\nFrobnicate\n").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.to_string().contains("Frobnicate"));
        assert!(
            parse("Sleep soon")
                .unwrap_err()
                .to_string()
                .contains("duration")
        );
        assert!(parse("Screenshot ../x").is_err());
        assert!(parse("Type \"open").is_err());
    }

    #[test]
    fn words_follow_shell_quoting() {
        assert_eq!(
            words(r#"Exec "sed -i 's/\"a\": 2/\"a\": 5/' f" # note"#).unwrap(),
            ["Exec", r#"sed -i 's/"a": 2/"a": 5/' f"#]
        );
        assert_eq!(words("Type 'a # b'").unwrap(), ["Type", "a # b"]);
        assert_eq!(unescape(r"x\d\n\\"), "x\\d\n\\");
    }

    #[test]
    fn huge_durations_are_parse_errors() {
        // `Duration::from_secs_f64` panicked on these.
        for step in [
            "Sleep 1e300s",
            "Set Timeout 1e20s",
            "Wait \"x\" 1e300s",
            "Sleep 3601s",
        ] {
            let error = parse(step).unwrap_err();
            assert!(
                error.to_string().contains("bad duration"),
                "{step}: {error}"
            );
        }
        assert!(parse("Wait /x/ 1e300s").is_err());
        assert_eq!(parse_duration("3600s"), Some(MAX_DURATION));
        assert_eq!(parse_size("80x24"), Some((80, 24)));
        assert_eq!(parse_duration("1.5ms"), Some(Duration::from_micros(1500)));
    }

    #[test]
    fn sizes_are_bounded() {
        for size in [
            "1x5",
            "5x1",
            "0x0",
            "501x10",
            "10x201",
            "65535x65535",
            "7000x2",
        ] {
            assert!(
                parse(&format!("Set Size {size}")).is_err(),
                "Set Size {size}"
            );
            assert!(parse(&format!("Resize {size}")).is_err(), "Resize {size}");
        }
        let tape = parse("Set Size 500x200\nResize 2x2\n").unwrap();
        assert_eq!((tape.columns, tape.rows), (500, 200));
    }

    #[test]
    fn write_stays_in_the_workspace() {
        for path in ["/tmp/x", "../x", "a/../../x", "a/..", ""] {
            let error = parse(&format!("Write '{path}' hi")).unwrap_err();
            assert!(error.to_string().contains("Write path"), "{path}: {error}");
        }
        assert!(parse("Write a/b.txt hi\nWrite ./c hi\n").is_ok());
    }

    #[test]
    fn keys_send_their_bytes() {
        assert_eq!(Key::Ctrl('C').bytes(), "\x03");
        assert_eq!(Key::Down.bytes(), "\x1b[B");
        assert_eq!(Key::Ctrl('C').label(), "Ctrl+C");
    }

    #[test]
    fn presentation_and_outputs() {
        let tape = parse(
            "Set WindowFrame off\nSet Caption \"Save, and it redraws\"\nSet KeyOverlay off\n\
             Output gif png\nOutput media/demo.html\n",
        )
        .unwrap();
        assert_eq!(tape.window_frame, Some(false));
        assert_eq!(tape.key_overlay, Some(false));
        assert_eq!(tape.caption.as_deref(), Some("Save, and it redraws"));
        assert_eq!(
            tape.outputs.unwrap(),
            [
                Output {
                    format: Format::Gif,
                    path: None
                },
                Output {
                    format: Format::Png,
                    path: None
                },
                Output {
                    format: Format::Html,
                    path: Some("media/demo.html".into())
                },
            ]
        );
        let defaults = parse("Type x\n").unwrap();
        assert_eq!((defaults.window_frame, defaults.key_overlay), (None, None));
        for (bad, message) in [
            ("Set WindowFrame maybe", "on or off"),
            ("Output shot.png", "named by Screenshot"),
            ("Output ../x.gif", "stay in the output directory"),
            ("Output", "needs a format"),
        ] {
            let error = parse(bad).unwrap_err();
            assert!(error.to_string().contains(message), "{bad}: {error}");
        }
    }

    #[test]
    fn held_keys_and_video_settings() {
        let tape = parse(
            "Set Framerate 35\nSet FontSize 12\nSet KittyKeyboard on\n\
             Set KeyRepeat 250ms 30ms\nKeyDown w\nKeyUp w\nHold Up 2s\nHold Ctrl+F 100ms\n\
             Output apng raycast.apng\n",
        )
        .unwrap();
        assert_eq!(tape.frame_rate, Some(35.0));
        assert_eq!(tape.font_size, Some(12));
        assert!(tape.kitty_keyboard);
        assert_eq!(
            tape.key_repeat,
            Some((Duration::from_millis(250), Duration::from_millis(30)))
        );
        assert!(matches!(tape.steps[0].1, Step::KeyDown(Press::Char('w'))));
        assert!(matches!(tape.steps[1].1, Step::KeyUp(Press::Char('w'))));
        assert!(matches!(
            tape.steps[2].1,
            Step::Hold { key: Press::Key(Key::Up), duration } if duration == Duration::from_secs(2)
        ));
        assert!(matches!(
            tape.steps[3].1,
            Step::Hold {
                key: Press::Key(Key::Ctrl('F')),
                ..
            }
        ));
        assert_eq!(tape.outputs.as_ref().unwrap()[0].format, Format::Apng);
        assert_eq!(
            tape.outputs.as_ref().unwrap()[1].path.as_deref(),
            Some("raycast.apng")
        );
        let defaults = parse("Type x\n").unwrap();
        assert!(defaults.frame_rate.is_none() && !defaults.kitty_keyboard);
        for (bad, message) in [
            ("Set Framerate 0", "bad frame rate"),
            ("Set Framerate 61", "bad frame rate"),
            ("Set FontSize 2", "bad font size"),
            ("Set KeyRepeat 200ms", "needs an argument"),
            ("Set KeyRepeat 200ms 0ms", "more than 0"),
            ("KeyDown", "needs an argument"),
            ("KeyDown ww", "not a key"),
            ("Hold w", "needs an argument"),
            ("Hold w soon", "bad duration"),
        ] {
            let error = parse(bad).unwrap_err();
            assert!(error.to_string().contains(message), "{bad}: {error}");
        }
    }

    #[test]
    fn shells() {
        assert_eq!(parse("Set Size 10x2\n").unwrap().shell, Shell::Bash);
        let tape = parse("Set Shell fish\n").unwrap();
        assert_eq!(tape.shell, Shell::Fish);
        let error = parse("\nSet Shell pwsh\n").unwrap_err().to_string();
        assert!(
            error.contains("line 2") && error.contains("unknown shell"),
            "{error}"
        );
    }
}
