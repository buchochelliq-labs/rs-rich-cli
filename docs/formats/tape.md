# The tape language

A tape scripts a terminal session for `rich record`: type, press keys, wait
for text on the screen, take screenshots. This page is the language
rs-rich-record reads and what a run promises, decided in
[#956](https://github.com/buchochelliq-labs/rs-rich-cli/issues/956) items 4,
5, 7, 9, 10, 12, 13 and 14. It is a promise for the life of rs-rich-record
1.x.

Every tape in `docs/tapes/` (the live ones in `docs/tapes/live/` too), and
`crates/rich-record/tests/fixtures/every-command.tape`, which uses every
command and setting, is a golden fixture: each parses to
the steps recorded in `crates/rich-record/tests/golden/tapes.txt`
(`tests/tape_golden.rs`), in every release of 1.x.

The language is VHS-like, not VHS's. `Screenshot` takes a name, not a path;
`Output` names a format or a file; `Wait` takes text or a `/regex/`; and
VHS's `Require`, `Source`, `Copy`, `Paste` and `Set Theme` are not commands
here. A VHS tape does not, in general, run as it is.

## Versions

The tape-language version is `major.minor`, and follows rs-rich-record's
own: rs-rich-record 0.1.x reads tape version **0.1**
(`rich_record::tape::TAPE_VERSION`). Every command and setting on this page
is in 0.1, the first version written down; a later one says which version
added it.

A tape may say which version it needs:

```text
Set TapeVersion 0.1
```

A recorder that reads an older version refuses the tape before it runs it,
naming both versions. Without the line, a tape is read by any recorder.

What a recorder does with what it does not know:

| In the tape | What happens |
|---|---|
| A `Set` it does not know | Ignored, with a warning naming the setting and the recorder's version |
| An `Output` word that is neither a format nor a file ending in one | Skipped, with a warning; the text grids are still written |
| A command it does not know | An error at its line, saying the tape may need a newer recorder and which tape version this one reads. Skipping a step would make the screenshots lie |
| A `Set Shell` it does not know | An error: it decides what runs |

`rich record` reports a tape that does not parse and carries on with the
next one, as it does for a tape that fails to run.

## Lines and words

A tape is UTF-8 text, one step per line. Leading and trailing whitespace is
dropped; a blank line, or one whose first character is `#`, is a comment.

A line is split into words as a POSIX shell splits them:

- whitespace separates words;
- `'…'` groups its text as it is;
- `"…"` groups its text, where a backslash escapes only `"`, `\`, `$` and
  `` ` ``;
- outside quotes, `\` makes the next character part of the word;
- `#` at the start of a word begins a comment to the end of the line.

The first word is the command; the rest are its arguments.

Two forms are read before the line is split, so a pattern keeps its
backslashes:

- `Wait /pattern/`, with an optional timeout and an optional `# comment`
  after it: the pattern runs to the last `/` on the line after which the
  rest still reads as a timeout or a comment;
- `Mask /pattern/ replacement`: the replacement is one word, split as
  above (a `# comment` may follow it).

`Type a  b` (unquoted) types `a b`: its words are joined with one space.
Quote the text to keep it as it is. `Write`'s text takes the escapes `\n`,
`\t`, `\\`, `\"` and `\'` after the line is split; anything else is kept as
written.

## Patterns

`Wait /…/` and `Mask /…/` take a regular expression in
[fancy-regex](https://docs.rs/fancy-regex)'s syntax, as of the version in
use: Rust's `regex` syntax, with lookaround and backreferences. A docs tape
waits with `/^(?![\s\S]*░)[\s\S]*PAUSED/`, for instance. One match may take
at most 1,000,000 backtracking steps (`tape::BACKTRACK_LIMIT`): a pattern
that needs more is an error naming its line (in a `Wait`, the run fails; in
a `Mask`, the write or check does), never a hang. A pattern that does not
compile is a parse error.

`Wait "text"` matches text the screen contains. A `Wait` matches the screen,
and any screen shown since the step before it began, so fast output that
scrolls past is not missed.

Two `Wait`s in a row are a sequence: the second looks at the screen the
first matched on and those after it, not at what was shown before. So
`Wait /working/` then `Wait /done/` waits for a `done` that comes with or
after `working`, and is not answered by a `done` that was on screen when
the step before them began. A step between them (a `Sleep`, a key) starts
the next `Wait` from the screen as it is then.

A `Mask` replacement may name the pattern's groups: `$1` or `${1}` by
number, `$name` or `${name}` by name (a name runs as far as letters, digits
and `_` go, so write `${1}ms` where a letter follows), and `$$` is a `$`.
Three docs tapes rely on it (`Mask /(?m)^.{10}(.{80}).*$/ "$1"`). A
reference to a group the pattern does not have is a parse error at the
mask's line, so `"$HOME"` cannot silently become nothing. Masks apply in
order, to the text grids only.

## Settings

| Setting | Values | Default |
|---|---|---|
| `Set Size 100x28` | columns x rows, 2x2 to 500x200 | `100x28` |
| `Set Title "…"` | the window's title, in the frame, the cast and the page | the tape's name |
| `Set TypingDelay 40ms` | the pause after each character `Type` types | `40ms` |
| `Set Timeout 15s` | how long a `Wait` without a timeout waits | `15s` |
| `Set Env NAME value` | a variable for the shell and `Exec`; set after the pinned ones, so it wins | none |
| `Set Shell bash` | `bash`, `zsh`, `fish` or `sh` | `bash` |
| `Set WindowFrame on` | the window frame (title bar and buttons) around stills and video | `on` |
| `Set Caption "…"` | a line of text under stills, video and the page's player | none |
| `Set KeyOverlay on` | keys shown as they are pressed, in video and the player | `on` |
| `Set Framerate 12` | video frames a second, 1 to 60 | `12` |
| `Set FontSize 16` | the text size of video frames, in pixels, 4 to 64 | `16` |
| `Set KittyKeyboard off` | report the kitty keyboard protocol, so a program can turn it on and hear releases | `off` |
| `Set KeyRepeat 200ms 33ms` | a held key's autorepeat: the delay, then the interval (more than 0) | `200ms 33ms` |
| `Set Audio off` | record the program's sound ([the sound format](rraudio.md)) | `off` |
| `Set TapeVersion 0.1` | the tape version the tape needs | none |

`on`/`off` may also be written `true`/`false`. A duration is a number,
fractions allowed, followed by `ms` or `s`, at most `3600s`.

## Commands

| Command | What it does |
|---|---|
| `Type "text"` | Type into the terminal, a character at a time, `TypingDelay` apart |
| `Paste "text"` | Paste the text at once, between the bracketed-paste marks when the program asked for them (mode 2004), else as it is; `\n` is a line break, `\t` a tab, `\\` a backslash |
| a key, with an optional count | Press it (and, when the program hears releases, let it go); `Down 3` presses Down three times |
| `KeyDown KEY`, `KeyUp KEY` | Hold a key (a name or one character) down; let it go. A held key autorepeats while the steps after it run; every key still held is let go when the tape ends |
| `Hold KEY 2s` | Hold a key for a while, then let it go |
| `Click X Y [N]`, `RightClick`, `MiddleClick`, `DoubleClick X Y` | The mouse at a cell (column, row, from 0 at the top left), as SGR reports; `N` repeats |
| `Drag X Y X2 Y2` | Press the left button, move a cell at a time, release |
| `ScrollUp X Y [N]`, `ScrollDown X Y [N]` | One turn of the wheel; `N` repeats |
| `MouseMove X Y` | Move the pointer with no button held |
| `Sleep 500ms` | Pause |
| `Wait "text" [timeout]`, `Wait /pattern/ [timeout]` | Wait until the screen shows it; a timeout fails the run, naming the line |
| `Screenshot NAME` | Keep the screen. A name is letters, digits, `-` and `_`, and is taken once in a tape |
| `Hide`, `Show` | Leave the steps between out of the recording |
| `Resize 80x24` | Resize the terminal, within the sizes `Set Size` takes |
| `Write PATH "text"` | Create a file in the workspace; the path is relative and stays in it (no `..`) |
| `Exec "command"` | Run a command with `sh -c` in the workspace, outside the terminal, for at most 60 seconds; a failure fails the run with its error output |
| `Mask /pattern/ "text"` | Replace matches in the text grids, for output that differs on every run |
| `Output gif png`, `Output demo.html` | Write only these formats (`png`, `svg`, `cast`, `gif`, `apng`, `mp4`, `html`), or name the file a per-tape format goes to (relative, in the output directory). Words and lines add up. Without `Output`, every format but `apng` |

### Key names

`Enter`, `Tab`, `Space`, `Backspace`, `Escape`, `Delete`, `Insert`, `Up`,
`Down`, `Left`, `Right`, `Home`, `End`, `PageUp`, `PageDown`, `Shift+Tab`,
`F1` to `F24`, `Ctrl+` a letter or one of `@[\]^_`, `Alt+` a printable
character, and the arrows, `Home`, `End`, `PageUp`, `PageDown`, `Delete`,
`Insert` and function keys after any of `Shift+`, `Alt+` and `Ctrl+`, each
once, in any order (`Alt+Left`, `Ctrl+Shift+PageDown`). Names are
case-sensitive; `Ctrl+c` is `Ctrl+C`. `KeyDown`, `KeyUp` and `Hold` also take
one character (`KeyDown w`).

This is the tape's own grammar, VHS-style. rs-rich-interact reads key
bindings in another (`ctrl+c`, lower case, `shift+tab`), and rs-rich-embed
turns its keys into bytes from interact's. The three are kept apart on
purpose: each reads the names its own users write, and a tape is not a
binding file. They are not unified.

What a key sends: the bytes xterm sends, or the kitty keyboard protocol's
escapes once the program has turned the protocol on (`Set KittyKeyboard on`).
F21 to F24 have no xterm form and go as the protocol's codes.

## The run

A tape runs in its shell on a real PTY, started without the user's profile
or rc files and with the same `❯` prompt in every shell, in a fresh
workspace: a new directory under the system's temporary directory, readable
by its owner alone, removed when the run ends. The shell and `Exec` see
these variables and no others, so no token or secret in the caller's
environment reaches a recording:

| Variable | Value |
|---|---|
| `PATH` | the caller's `--bin-dir` (made absolute) first, then the caller's `PATH` |
| `HOME` | `.home` in the workspace |
| `XDG_CONFIG_HOME` | `$HOME/.config` |
| `INPUTRC` | `$HOME/.inputrc` (bracketed paste off) |
| `TERM` | `xterm-256color` |
| `COLORTERM` | `truecolor` |
| `LANG`, `LC_ALL` | `C.UTF-8` |
| `TZ` | `UTC` |
| `PROMPT_COMMAND` | empty |
| `HISTFILE` | `/dev/null` |
| `PS1` | the prompt, for `bash` and `sh` |
| `ZDOTDIR` | `$HOME`, for `zsh` (its `.zshrc` sets the prompt) |
| `REPO` | the directory the caller names (`rich record`: where it was started), so a tape can copy fixtures |
| `RICH_RECORD_AUDIO` | with sound, the directory streams go in |
| `Set Env` | each, last |

Adding a variable is a minor change; removing one, or changing a value, is
a major one.

The programs a run starts: the tape's shell; `sh -c` for each `Exec`;
`bash` (to read its version, when the tape runs in bash); and FFmpeg with
`libx264` for an MP4 (`-c:v libx264`, AAC for sound). Nothing else.
`record::requirements` lists those a tape needs and whether each is there,
and `rich record` reports them before running anything: a missing shell
fails the tape, an old bash (macOS ships 3.2) is a warning, and a missing
FFmpeg or encoder skips the MP4. Linux and macOS are supported; Windows
builds through ConPTY, needs the tape's shell on `PATH`, and is
experimental.

## Trust and limits

**A tape is code.** `Exec` and `Type` run with the user's permissions, and
the files a tape names are read and written as the user. The tape, and the
files it names, are trusted. These are not, and each is bounded:

- what the recorded program writes to the terminal: its output, escape
  sequences, images and queries;
- the files the program writes, its `.pcm` sound streams included;
- the committed `<name>.txt` and `provenance.json` that `--check` and the
  next write read back.

| Bound | Value |
|---|---|
| A run, from the shell's start | 1 hour (`record::MAX_RUN`): every `Sleep`, `Wait` and `Hold` ends by it, and a repeated key, mouse step or `Type` stops at it |
| `Sleep`, `Wait`, `Hold`, `Set Timeout` | 3600 s each |
| `Exec` | 60 s (`record::EXEC_TIMEOUT`); the first 64 KiB of its error output is kept |
| A terminal | 2x2 to 500x200 |
| Video and the page's player | the first 5 minutes; asking for them for a longer recording is an error (`--no-video`) |
| The cast | 256 MiB of output and input (`session::MAX_CAST_BYTES`); past it no cast is written |
| One pattern match | 1,000,000 backtracking steps |
| An image drawn | 100 million pixels; a GIF 65535 pixels a side |
| Sound | 512 MiB of streams read; a track of 2²⁷ samples; 8 to 384 kHz, 1 to 8 channels |
| One escape string (OSC, DCS, APC) | 32 MiB; a picture 4096² pixels; 64 MiB of pictures kept |
| Answers to the program's queries | 4 KiB waiting |

Raising a bound is a minor change. Past one, the run, write or check fails
with an error that says so, or the input is skipped with a warning; nothing
panics. Kitty images sent by file, temporary file or shared memory are
refused: only data in the escape is read. Text that comes from the program
or a committed file and reaches the terminal (a `--check` diff, the screen
a timed-out `Wait` left) shows control and format characters visibly.

## What a run writes

Under the output directory (`rich record --output DIR` writes to
`DIR/<tape>/`):

- `<name>.txt` for each screenshot, always, and `<name>.png` and
  `<name>.svg` when asked;
- `<stem>.cast`, `.gif`, `.apng`, `.mp4` and `.html` (or the `Output`
  path), when asked;
- `<stem>.wav` beside the first of the GIF, APNG, page and cast written,
  when the program played sound (an MP4 carries it as AAC instead);
- `provenance.json` ([its format](provenance.md)).

The names are promised. Each file is valid in its format, and the page is
self-contained (no request leaves it); pixels and bytes are not promised:
fonts, rasteriser and encoders may change in a minor release.

**The text grid** is what `--check` compares, byte for byte. Its format is
frozen: UTF-8, LF line endings, one line a row with trailing spaces
trimmed, a final line feed, each cell's text as the program wrote it (a
grapheme cluster as rich prints it), images not shown, masks applied. Its
content may change in a minor release when the emulator is fixed, or when
rs-rich-ext's frame text changes; the changelog then says "re-record" and
the release re-records the docs tapes. `--check` compares text only: not
colours, attributes, images, the cast or the files beside them. A missing
grid and one that cannot be read are reported as such.

**The cast** is [asciicast v2](https://docs.asciinema.org/manual/asciicast/v2/),
promised for 1.x: a header (`version`, `width`, `height`, `title`, `env`
with `TERM` and the shell the tape ran in, and `theme`), with no timestamp,
so a recording repeats; then `"o"` events, the program's output as it wrote
it, escape sequences included; `"i"` events, every key typed while shown;
and `"r"` events for resizes. What a `Hide` covers is in neither. Output
over 32 KiB within one frame is recorded as a repaint of the screen.
