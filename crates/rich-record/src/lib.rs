//! Record scripted terminal sessions: tapes (#599).
//!
//! **Guide:** [Terminal
//! recordings](https://buchochelliq-labs.github.io/rs-rich-cli/recordings/) on
//! the rs-rich site shows it in use; these pages are the API reference.
//!
//! A tape scripts a session: type, press keys, wait for text on the screen,
//! take screenshots. [`record::record`] runs it in its shell on a real PTY
//! with a pinned environment, follows the screen with a VT emulator, and
//! returns a [`Recording`]: the screenshots and a timeline.
//! [`record::write`] turns it into the files the tape's `Output` lines ask
//! for, or the [`Formats`] the caller chooses ([`WriteOptions`]):
//!
//! - per screenshot, a text grid, a PNG in a window frame and an SVG with
//!   selectable text (drawn by rs-rich-ext's frame exporter);
//! - an asciinema v2 cast with input events and the theme in its header;
//! - a GIF and an animated PNG (APNG) with a key overlay, and an MP4 when
//!   FFmpeg is installed, at the tape's frame rate, from every settled
//!   screen update;
//! - a self-contained HTML page with a small player and the screenshots;
//! - `provenance.json`, which says where it came from.
//!
//! [`record::check`] compares a new run's text grids with committed ones, so
//! documentation media cannot drift from the program it shows.
//!
//! ```no_run
//! # #[cfg(feature = "record")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use rich_record::Options;
//! use rich_record::record;
//! use rich_record::{Provenance, WriteOptions};
//!
//! let source = std::fs::read("docs/tapes/demo.tape")?;
//! let tape = rich_record::tape::parse(&String::from_utf8_lossy(&source))?;
//! for requirement in record::requirements(&tape, &WriteOptions::default()) {
//!     if !requirement.is_met() {
//!         eprintln!("{requirement}");
//!     }
//! }
//! let recording = record::record(&tape, "demo", &Options::default())?;
//! let options = WriteOptions::default().provenance(Provenance::new("docs/tapes/demo.tape", source));
//! let written = record::write(&recording, "media/demo".as_ref(), &options)?;
//! for skipped in &written.skipped {
//!     eprintln!("skipped {}: {}", skipped.path.display(), skipped.reason);
//! }
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "record"))]
//! # fn main() {}
//! ```
//!
//! The parser and the emulator need no PTY, and the emulator needs no
//! feature:
//!
//! ```
//! use rich_record::terminal::Terminal;
//! use rich_record::Theme;
//!
//! # #[cfg(feature = "record")]
//! # {
//! let tape = rich_record::tape::parse("Set Size 20x3\nType \"echo hi\"\nEnter\nScreenshot hi\n")?;
//! assert_eq!(tape.screenshots(), ["hi"]);
//! # }
//!
//! let mut terminal = Terminal::new(3, 20);
//! terminal.process(b"$ echo hi\r\nhi\r\n$ ")?;
//! let snapshot = terminal.snapshot(&Theme::default());
//! assert_eq!(snapshot.text_grid(), "$ echo hi\nhi\n$\n");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # The API
//!
//! The main types are at the crate root: [`Tape`], [`Recording`],
//! [`Snapshot`], [`Theme`], [`Formats`], [`WriteOptions`] and the errors.
//! The modules hold the rest, each type at one path:
//!
//! | Module | What |
//! |---|---|
//! | [`terminal`] | the emulator, [`terminal::Terminal`], and its read-only [`terminal::Screen`] view |
//! | [`screen`] | a snapshot's [`screen::Cell`]s and image [`screen::Tile`]s |
//! | [`render`] | [`render::Look`], [`render::Fonts`], [`render::segments_png`] and [`render::frame_png`] (feature `render`) |
//! | [`tape`] | the tape language: [`tape::parse`], [`tape::Step`], [`tape::Pattern`], [`tape::Mask`] (feature `record`) |
//! | [`record`] | [`record::record`], [`record::write`], [`record::check`], [`record::requirements`] (feature `record`) |
//! | [`session`] | the [`session::Timeline`] a run records (feature `record`) |
//! | [`keyboard`] | keys as a terminal sends them, kitty protocol included (feature `record`) |
//! | [`audio`] | the sound format a program writes, and a recording's track (feature `record`) |
//!
//! # Features
//!
//! | Feature | Default | What |
//! |---|---|---|
//! | `record` | yes | the recorder: tapes, the PTY, `write` and `check`, sound, casts, GIF, APNG, MP4, the page. Implies `render`. |
//! | `render` | with `record` | drawing screens as pixels: PNG and SVG stills, `segments_png`, `frame_png`, the embedded fonts (2.1 MB) |
//!
//! With neither (`default-features = false`) the crate is the emulator alone:
//! [`terminal`], [`screen`], [`Snapshot`] and [`Theme`], with no PTY, fonts or
//! encoders. rs-rich-embed builds it so; rs-rich-cli's `png` feature takes
//! `render` without the recorder.
//!
//! # Dependencies and SemVer
//!
//! rs-rich and rs-rich-ext are public dependencies: [`rich::Segment`] and
//! [`rich::terminal_theme::TerminalTheme`] are in `render::segments_png`
//! and [`Theme`]'s conversions, and `rich_ext::frame::Frame` in
//! `render::frame_png` and [`Snapshot::to_frame`], [`Snapshot::from_frame`]
//! and [`Snapshot::export_frame`]. A major of either is a major of
//! rs-rich-record, and a major of rs-rich-record is a major of
//! rs-rich-embed. Every other dependency is private: vt100 behind
//! [`terminal::Screen`], fancy-regex behind `tape::Pattern` and
//! `tape::Mask`, portable-pty, png, gif, flate2, fontdue, ttf-parser,
//! color_quant and serde_json. [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-record-v0.1.0/crates/rich-record/tests/dependencies.rs) pins the list.
//!
//! Every public type is `Send + Sync` ([`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-record-v0.1.0/crates/rich-record/tests/auto_traits.rs)). No public
//! trait is defined here.
//!
//! # What is promised
//!
//! - **The tape language** ([`docs/formats/tape.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/tape/)): its grammar, commands,
//!   settings, defaults and limits hold for 1.x, and every docs tape is a
//!   golden fixture that parses to the same steps. A tape may say which
//!   version it needs (`Set TapeVersion`); an unknown setting is ignored with
//!   a warning, an unknown `Output` word skipped, and an unknown command
//!   is an error that says a newer recorder may know it. The language is
//!   VHS-like, not VHS's.
//! - **The text grid** (`<name>.txt`, what `--check` compares): its format
//!   is frozen (UTF-8, LF, one line a row, trailing spaces trimmed, a final
//!   line feed, each cell's text as the program wrote it, images not
//!   shown); its content may change in a minor when the emulator is fixed,
//!   with a "re-record" note. `record::check` compares text only.
//! - **The cast** is asciicast v2, with the shell the tape ran in.
//! - **The other outputs** (PNG, SVG, GIF, APNG, MP4, HTML, WAV) promise
//!   their names and that each is valid in its format, not pixels or bytes:
//!   fonts, rasteriser and encoders may change in a minor. The MP4 is H.264
//!   (FFmpeg's `libx264`), with AAC sound.
//! - **`provenance.json`** ([`docs/formats/provenance.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/provenance/)) and the **sound
//!   format** ([`docs/formats/rraudio.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/rraudio/)) are written down, with golden
//!   files.
//!
//! # Trust, the environment and limits
//!
//! A tape is code: `Exec` and `Type` run with the user's permissions, and
//! the files it names are read and written as the user. The tape is
//! trusted. What the recorded program writes to the terminal (output,
//! escape sequences, images, queries), the files it writes (`.pcm` sound
//! streams included), and the committed `.txt` and `provenance.json` that
//! `check` and `write` read back are not. Each has a bound, and an error,
//! never a panic, past it:
//!
//! | Bound | Value |
//! |---|---|
//! | A run, from the shell's start (`record::MAX_RUN`) | 1 hour |
//! | A `Sleep`, `Wait`, `Hold` or `Timeout` (`tape::MAX_DURATION`) | 1 hour |
//! | An `Exec` command (`record::EXEC_TIMEOUT`); its error output kept | 60 s; 64 KiB |
//! | A terminal (`tape::MAX_COLUMNS` x `tape::MAX_ROWS`) | 500 x 200 |
//! | Video, the page's player (`session::MAX_VIDEO`) | 5 minutes |
//! | The cast's output and input (`session::MAX_CAST_BYTES`) | 256 MiB |
//! | One match of a `Wait` or `Mask` pattern (`tape::BACKTRACK_LIMIT`) | 1,000,000 backtracking steps |
//! | An image to draw (`render::MAX_PIXELS`) | 100 megapixels |
//! | Sound streams read (`audio::MAX_SOUND_BYTES`); a track (`audio::MAX_TRACK_SAMPLES`) | 512 MiB; 2²⁷ samples |
//! | A stream's rate and channels (`audio::SAMPLE_RATES`, `audio::MAX_CHANNELS`) | 8 to 384 kHz; 1 to 8 |
//! | One escape string (OSC, DCS, APC); a picture | 32 MiB; 4096² pixels |
//! | Answers to the program's queries waiting | 4 KiB |
//!
//! Raising a bound is a minor change. Kitty images sent by file, temporary
//! file or shared memory are refused: only data in the escape is read.
//! Text from an untrusted source that reaches a terminal (the `Display` of
//! a `check` problem and of a `Wait` that timed out) shows control and
//! format characters visibly; the typed fields keep the raw text. The
//! shell runs in a fresh workspace readable by its owner alone, removed
//! afterwards, with only the environment [`docs/formats/tape.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/tape/) lists, so
//! no token or secret in the caller's environment reaches a recording. The
//! variables and their values are promised: one is added in a minor, and
//! removed or changed only in a major.
//!
//! The emulator follows vt100's VT/xterm subset, rich's cluster widths,
//! Kitty, Sixel and iTerm2 images, the kitty keyboard flags and
//! synchronized updates (mode 2026), and answers DA1, the 2026 mode query,
//! the cursor position (`CSI 6 n`) and, when reported, the kitty keyboard
//! query. Any other sequence is passed over silently; colour queries
//! (OSC 10/11) get no answer; OSC 8 links keep their text without the link;
//! window titles are ignored; a [`screen::Cell`] keeps bold, italic and
//! underline, with dim and reverse folded into its colours.
//!
//! # Programs it runs, and platforms
//!
//! The tape's shell (`bash` by default, or `zsh`, `fish`, `sh`), `sh -c`
//! for each `Exec`, `bash` to read its version, and `ffmpeg` (with
//! `libx264`) for the MP4: `record::requirements` lists those a tape needs,
//! and whether each is there. Nothing else: the caller fills in
//! `provenance.json`'s tool and commit. Linux and macOS are supported.
//! Windows builds through ConPTY, needs the tape's shell on `PATH`, and is
//! experimental.

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]
// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(clippy::return_self_not_must_use)]

mod emulator;
mod graphics;
#[cfg(feature = "record")]
mod keys;
#[cfg(feature = "render")]
mod output;
#[cfg(feature = "record")]
mod pty;
#[cfg(feature = "record")]
mod recorder;
mod snapshot;
#[cfg(feature = "record")]
mod sound;
#[cfg(feature = "record")]
mod tapes;
#[cfg(feature = "record")]
mod text;

pub use snapshot::{Packed, Snapshot, Theme};

#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub use recorder::{
    Formats, Options, Problem, Provenance, RecordError, Recording, Skipped, WriteError,
    WriteOptions, Written,
};
#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub use tapes::{Format, Output, ParseError, Tape, Warning};

pub mod terminal {
    //! The VT emulator, with every grapheme cluster as wide as rich
    //! measures it, and a read-only view of its screen.
    //!
    //! [`Terminal`] takes a program's output ([`Terminal::process`]) and
    //! keeps the screen; [`Terminal::screen`] reads it through a
    //! [`Screen`]: its size, the cursor, the input modes the program set
    //! (bracketed paste, application cursor keys, the mouse modes) and
    //! cells with their clusters resolved. The view is this crate's own,
    //! so a front end (rs-rich-embed) does not follow the emulator's
    //! dependencies' versions.

    pub use crate::emulator::{
        Cursor, KeyboardFlags, MouseEncoding, MouseMode, Screen, ScreenCell, ScreenColor, Terminal,
    };
}

pub mod screen {
    //! What a [`Snapshot`](crate::Snapshot) holds: cells resolved to
    //! colours, and the images a program drew, as tiles over them.

    pub use crate::graphics::Tile;
    pub use crate::snapshot::{Cell, Rgb};
}

#[cfg(feature = "render")]
#[cfg_attr(docsrs, doc(cfg(feature = "render")))]
pub mod render {
    //! Drawing screens as pixels: `Snapshot::to_png`, and rendered output
    //! that never ran on a PTY: the segments a [`rich::Console`] recorded
    //! ([`segments_png`], rich-cli's `--export-png`) or a rich-ext frame
    //! ([`frame_png`]), in the screenshots' font, theme and window frame.
    //!
    //! Text uses DejaVu Sans Mono, embedded in the crate under the Bitstream
    //! Vera licence (`fonts/LICENSE-DejaVu`), or a font of the caller's
    //! ([`Fonts::load`]). Emoji are drawn in colour from Twemoji, also
    //! embedded, under CC BY 4.0 (`fonts/LICENSE-Twemoji`). Box-drawing,
    //! block and braille characters are drawn as geometry, so borders join.

    pub use crate::output::{
        FontError, Fonts, Look, MAX_PIXELS, PngError, frame_png, segments_png,
    };
}

#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub mod tape {
    //! The tape language: one step per line. The grammar, every command and
    //! setting with the version it appeared in, the defaults and the limits
    //! are written down in [`docs/formats/tape.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/tape/), a promise for 1.x.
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
    //! Set Audio on               # record the program's sound (off; see crate::audio)
    //! Set TapeVersion 0.1        # refuse to run on a recorder that reads less
    //! Write data.json '{"a": 1}' # create a file in the workspace (\n, \t escapes)
    //! Exec "sed -i s/1/2/ data.json"   # run a command outside the terminal
    //! Type "rich data.json"      # type into the shell, one character at a time
    //! Enter  Tab  Space  Backspace  Escape  Up  Down  Left  Right
    //! Home  End  PageUp  PageDown  Ctrl+C   # keys; an optional count repeats
    //! Alt+Left  Ctrl+Shift+PageDown  Shift+F5 # with modifiers
    //! KeyDown w  KeyUp w         # hold a key (or a character) down, let it go
    //! Hold Up 2s                 # hold a key for a while, then let it go
    //! Click 3 1  Drag 1 1 5 1  ScrollDown 4 4 3  # the mouse, at cells from 0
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
    //! Key names (`Enter`, `Ctrl+C`, `Alt+Left`, `Ctrl+Shift+PageDown`) are
    //! the tape's own grammar, VHS-style and case-sensitive, beside
    //! rs-rich-interact's (`ctrl+c`, lower case, for bindings): each reads
    //! the names its users write, and they are not unified.
    //!
    //! A held key autorepeats while the steps after `KeyDown` run (the most
    //! recently pressed one, as a keyboard repeats), and every key still
    //! held is let go when the tape ends. What a press, repeat and release
    //! send depends on the kitty keyboard flags the program pushed: see
    //! [`crate::keyboard`].

    pub use crate::tapes::{
        BACKTRACK_LIMIT, Button, FONT_SIZES, FRAME_RATES, Key, MAX_COLUMNS, MAX_DURATION, MAX_ROWS,
        MIN_COLUMNS, MIN_ROWS, Mask, Modifiable, Mouse, MouseAction, ParseErrorKind, Pattern,
        PatternError, Shell, Step, TAPE_VERSION, parse,
    };
}

#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub mod keyboard {
    //! Keys as a terminal sends them: the bytes a legacy terminal sends, or
    //! the kitty keyboard protocol's escapes when the program has turned
    //! the protocol on (<https://sw.kovidgoyal.net/kitty/keyboard-protocol/>).
    //!
    //! A tape can hold a key down (`KeyDown`, `Hold`) and let it go
    //! (`KeyUp`). What the program then reads depends on the flags it
    //! pushed, which the emulator follows
    //! ([`Terminal::keyboard_flags`](crate::terminal::Terminal::keyboard_flags)):
    //!
    //! - no flags (the protocol off, or never reported to the program): each
    //!   press and each autorepeat sends the key's legacy bytes, and a
    //!   release sends nothing, as on a terminal without the protocol;
    //! - `DISAMBIGUATE`: Escape, and keys with Ctrl or Alt, and the function
    //!   keys, as `CSI … u` escapes;
    //! - `REPORT_EVENTS` as well: repeats and releases of those keys are
    //!   reported (`CSI code;mods:2 u`, `:3`); keys that type text (letters,
    //!   Space) and Enter, Tab and Backspace still send their text on press
    //!   and repeat, and no release, as kitty does;
    //! - `ALL_AS_ESCAPES`: every key is an escape, text keys included, with
    //!   its repeats and releases when `REPORT_EVENTS` is set too.

    pub use crate::keys::{KeyEvent, Press};
}

#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub mod record {
    //! Running a tape ([`record()`]), writing what it produced ([`write()`]),
    //! checking it against committed text grids ([`check`]), and the
    //! programs a run needs ([`requirements`]).

    pub use crate::recorder::{
        Availability, EXEC_TIMEOUT, KEY_REPEAT, MAX_RUN, Purpose, Requirement, SkipReason, check,
        is_valid_stem, record, requirements, write,
    };
}

#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub mod session {
    //! What a run records: the [`Timeline`] of what happened while it was
    //! shown, and the screens after each settled update.

    pub use crate::pty::{FRAME_RATE, MAX_CAST_BYTES, MAX_VIDEO, Timeline, TimelineEvent};
}

#[cfg(feature = "record")]
#[cfg_attr(docsrs, doc(cfg(feature = "record")))]
pub mod audio {
    //! Sound in recordings: `Set Audio on` in a tape, or `rich record
    //! --audio`.
    //!
    //! The recorder makes a directory and names it in the recorded
    //! program's environment as [`ENV`] (`RICH_RECORD_AUDIO`). A program
    //! that plays sound writes what it plays there too, as well as playing
    //! it on its sound card. intuiTUIve's audio outputs do it by
    //! themselves. Each stream is a file of its own, ending `.pcm`: a
    //! 24-byte header, then the samples as they play, interleaved
    //! little-endian `f32`.
    //!
    //! | bytes | what |
    //! |-------|------|
    //! | 0..8  | the magic `RRAUDIO1` ([`MAGIC`]) |
    //! | 8..12 | samples a second (`u32` LE), within [`SAMPLE_RATES`] |
    //! | 12..14 | channels (`u16` LE), 1 to [`MAX_CHANNELS`] |
    //! | 14..16 | reserved: zero |
    //! | 16..24 | when the first sample played, nanoseconds since the Unix epoch (`u64` LE) |
    //!
    //! Sample `n` plays `n / rate` seconds after the time in the header. When
    //! the tape ends, the recorder puts every stream on the recording's
    //! clock: what played while the recording was hidden (`Hide`) is cut,
    //! as the frames are, and the streams are mixed into one [`Audio`]
    //! track. An MP4 carries it as AAC; the other outputs get a WAV beside
    //! them. A stream of another version (`RRAUDIO2`), one out of range, or
    //! one past [`MAX_SOUND_BYTES`] is skipped with a
    //! [`Warning::SoundSkipped`](crate::Warning::SoundSkipped). The format
    //! is written down, with golden files, in [`docs/formats/rraudio.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/rraudio/).

    pub use crate::sound::{
        Audio, ENV, HEADER, MAGIC, MAX_CHANNELS, MAX_SOUND_BYTES, MAX_TRACK_SAMPLES, SAMPLE_RATES,
        StreamProblem,
    };
}

/// The README's examples, compiled and run as doctests.
#[cfg(all(doctest, feature = "record"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
