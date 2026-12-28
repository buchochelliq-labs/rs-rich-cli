//! The VT emulator, with every grapheme cluster as wide as rich measures it.
//!
//! vt100 gives each character its own width, so a ZWJ sequence such as 👩‍👧
//! (woman, ZWJ, girl) takes four cells, ❤️ (heart, VS16) one, and a flag's
//! two regional indicators land in separate cells, where rich
//! ([`rich::cells::cell_len`]), and the terminals it targets, give each of them
//! two. Every column after such a cluster would shift. [`Terminal`] sits in
//! front of the parser and keeps each cluster in one cell of rich's width:
//!
//! - zero-width parts that change nothing (a combining accent, a ZWJ) are
//!   passed through, and vt100 appends them to the cell;
//! - otherwise the cluster's cell is reprinted as its first character and one
//!   zero-width marker (an unassigned code point vt100 appends), followed by
//!   filler cells up to rich's width. The marker names the whole cluster,
//!   interned by its text, and cells and screen text are read back through it
//!   ([`Screen`]).
//!
//! The reprint is sent to the emulator only; recorded output is untouched.
//!
//! It also follows what vt100 does not: the images a program draws (Kitty,
//! Sixel and iTerm2), shown in its snapshots; the kitty keyboard protocol's
//! flags the program pushes, pops and sets (`CSI > u`, `CSI < u`,
//! `CSI = u`), for each screen; and whether a synchronized update (mode
//! 2026) is open. It answers the queries a program waits on: primary device
//! attributes (DA1), the synchronized-output mode query, the cursor position
//! (`CSI 6 n`, and DEC's `CSI ? 6 n`) and, when reported, the kitty keyboard
//! query.

use std::collections::HashMap;
use std::fmt;

use unicode_width::UnicodeWidthChar;

use crate::graphics::Graphics;
use crate::snapshot::{Snapshot, Theme};

const ZWJ: char = '\u{200d}';
/// Markers: unassigned code points in the default-ignorable block
/// U+E0000–U+E0FFF, which vt100 treats as zero width. Tags (U+E0020–E007F)
/// and variation selectors (U+E0100–E01EF) are real text and stay clear.
const MARKER_FIRST: u32 = 0xE0200;
const MARKERS: usize = 0xE0FFF - 0xE0200 + 1;
/// Pads a cluster to rich's width: a private-use character one cell wide,
/// read back as a continuation of the cluster's cell.
const FILLER: char = '\u{10fffd}';
/// The most characters a cluster is followed for. Real clusters are far
/// shorter; past this, characters go to vt100 as they are, so a flood of
/// combining marks costs linear time, not quadratic.
const MAX_CLUSTER_CHARS: usize = 32;
/// The most of a CSI sequence's parameter and intermediate bytes kept.
/// The queries answered are a few bytes long, so a longer sequence is no
/// query, and one that never ends costs no more.
const MAX_CSI: usize = 32;
/// The most bytes of answers kept for the program until they are taken.
/// Past it, more are dropped, as by a terminal whose reply queue is full:
/// a program that asks and asks, with nobody taking the answers, costs no
/// more.
const MAX_REPLIES: usize = 4096;
/// The most bytes of one string sequence (OSC, DCS, APC) kept: an image a
/// program sends whole fits; a longer one is dropped.
const MAX_STRING: usize = 32 << 20;
/// How deep each screen's stack of kitty keyboard flags goes; a push past
/// it drops the oldest.
const MAX_KEYBOARD_STACK: usize = 32;
/// How an iTerm2 image's OSC starts.
const ITERM_FILE: &[u8] = b"1337;File=";

fn marker(c: char) -> Option<usize> {
    let index = (c as u32).checked_sub(MARKER_FIRST)? as usize;
    (index < MARKERS).then_some(index)
}

fn modifier(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

fn regional(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Ground,
    Escape,
    /// After ESC and intermediate bytes (0x20–0x2F), as in `ESC ( B`, up to
    /// the final byte.
    EscapeIntermediate,
    Csi,
    /// OSC, DCS, APC and the other string sequences, up to BEL or ST.
    Text,
    TextEscape,
}

/// The kitty keyboard protocol's flags: a stack for each screen, the top
/// the flags in force.
#[derive(Debug)]
struct Keyboard {
    main: Vec<u8>,
    alternate: Vec<u8>,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            main: vec![0],
            alternate: vec![0],
        }
    }
}

/// The cluster in the cell just printed, while it can still grow.
#[derive(Debug)]
struct Cluster {
    text: String,
    /// Characters in `text`.
    chars: usize,
    /// Cells its first character took in vt100.
    native: usize,
    /// Cells it takes now: `native` plus fillers.
    cells: usize,
    /// Its row and first column, once it has been reprinted.
    at: Option<(u16, u16)>,
}

/// The kitty keyboard protocol's flags
/// (<https://sw.kovidgoyal.net/kitty/keyboard-protocol/>), as a program
/// pushes and sets them: a set of the five bits the protocol defines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyboardFlags(u8);

impl KeyboardFlags {
    /// No flags: keys are sent as a legacy terminal sends them.
    pub const NONE: KeyboardFlags = KeyboardFlags(0);
    /// Disambiguate escape codes: the protocol's first flag.
    pub const DISAMBIGUATE: KeyboardFlags = KeyboardFlags(1);
    /// Report repeats and releases.
    pub const REPORT_EVENTS: KeyboardFlags = KeyboardFlags(2);
    /// Report alternate keys (the shifted key and the base layout's key).
    pub const REPORT_ALTERNATES: KeyboardFlags = KeyboardFlags(4);
    /// Report every key as an escape code, text keys included.
    pub const ALL_AS_ESCAPES: KeyboardFlags = KeyboardFlags(8);
    /// Report the text a key types along with it.
    pub const REPORT_TEXT: KeyboardFlags = KeyboardFlags(16);

    /// The flags of the protocol's number (`CSI > flags u`): bits the
    /// protocol does not define are dropped.
    #[must_use]
    pub const fn from_bits(bits: u8) -> KeyboardFlags {
        KeyboardFlags(bits & 31)
    }

    /// The protocol's number for these flags.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether every flag in `other` is set here.
    #[must_use]
    pub const fn contains(self, other: KeyboardFlags) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether no flag is set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for KeyboardFlags {
    type Output = KeyboardFlags;

    fn bitor(self, other: KeyboardFlags) -> KeyboardFlags {
        KeyboardFlags(self.0 | other.0)
    }
}

/// Which mouse events a program asked for (`CSI ? 9 h`, `1000`, `1002`,
/// `1003`): the events a front end reports to it, read from [`Screen`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseMode {
    /// None: the mouse is the front end's.
    #[default]
    None,
    /// Presses only (X10, mode 9).
    Press,
    /// Presses and releases (mode 1000).
    PressRelease,
    /// Presses, releases and motion with a button held (mode 1002).
    ButtonMotion,
    /// Presses, releases and every motion (mode 1003).
    AnyMotion,
}

/// How a program asked for mouse reports to be written (`CSI ? 1005 h`,
/// `1006`), read from [`Screen`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseEncoding {
    /// X10's: one byte for each coordinate, so at most column 223.
    #[default]
    Default,
    /// UTF-8 coordinates (mode 1005).
    Utf8,
    /// SGR: `CSI < b ; x ; y M` (mode 1006).
    Sgr,
}

/// A cell's colour as the program set it: the default, a palette index or
/// RGB. [`Snapshot`] resolves it through a [`Theme`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScreenColor {
    /// The terminal's default foreground or background.
    #[default]
    Default,
    /// An xterm 256-colour palette index (0 to 15 are the theme's).
    Indexed(u8),
    /// A 24-bit colour.
    Rgb(u8, u8, u8),
}

impl From<vt100::Color> for ScreenColor {
    fn from(color: vt100::Color) -> ScreenColor {
        match color {
            vt100::Color::Default => ScreenColor::Default,
            vt100::Color::Idx(index) => ScreenColor::Indexed(index),
            vt100::Color::Rgb(r, g, b) => ScreenColor::Rgb(r, g, b),
        }
    }
}

/// Where the cursor is, from 0 at the top left, and whether the program
/// shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Cursor {
    /// Its row.
    pub row: u16,
    /// Its column.
    pub column: u16,
    /// Whether it is shown (not hidden with `CSI ? 25 l`).
    pub visible: bool,
}

const BOLD: u8 = 1;
const DIM: u8 = 2;
const ITALIC: u8 = 4;
const UNDERLINE: u8 = 8;
const INVERSE: u8 = 16;

/// One cell of a [`Screen`], its grapheme cluster resolved: a cluster's
/// cell holds the whole cluster and is as wide as rich measures it; the
/// cells it covers after the first are continuations (width 0, no text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScreenCell<'a> {
    text: &'a str,
    width: u8,
    fg: ScreenColor,
    bg: ScreenColor,
    attributes: u8,
}

impl<'a> ScreenCell<'a> {
    /// What the cell shows: a character or a whole grapheme cluster, `" "`
    /// for an empty cell, and `""` for a continuation.
    pub fn text(&self) -> &'a str {
        self.text
    }

    /// The columns it covers, itself included: 1, 2 or more for a
    /// cluster, 0 for a continuation.
    pub fn width(&self) -> u8 {
        self.width
    }

    /// Whether it continues the cell before it (a wide character's or a
    /// cluster's).
    pub fn is_continuation(&self) -> bool {
        self.width == 0
    }

    /// Its foreground colour, as the program set it.
    pub fn fg(&self) -> ScreenColor {
        self.fg
    }

    /// Its background colour, as the program set it.
    pub fn bg(&self) -> ScreenColor {
        self.bg
    }

    /// Bold.
    pub fn bold(&self) -> bool {
        self.attributes & BOLD != 0
    }

    /// Dim (faint).
    pub fn dim(&self) -> bool {
        self.attributes & DIM != 0
    }

    /// Italic.
    pub fn italic(&self) -> bool {
        self.attributes & ITALIC != 0
    }

    /// Underlined.
    pub fn underline(&self) -> bool {
        self.attributes & UNDERLINE != 0
    }

    /// Reverse video: the colours swapped when drawn.
    pub fn inverse(&self) -> bool {
        self.attributes & INVERSE != 0
    }

    fn of(cell: &vt100::Cell, text: &'a str, width: u8) -> ScreenCell<'a> {
        let attributes = [
            (BOLD, cell.bold()),
            (DIM, cell.dim()),
            (ITALIC, cell.italic()),
            (UNDERLINE, cell.underline()),
            (INVERSE, cell.inverse()),
        ]
        .into_iter()
        .filter(|(_, on)| *on)
        .fold(0, |bits, (bit, _)| bits | bit);
        ScreenCell {
            text,
            width,
            fg: cell.fgcolor().into(),
            bg: cell.bgcolor().into(),
            attributes,
        }
    }

    const BLANK: ScreenCell<'static> = ScreenCell {
        text: " ",
        width: 1,
        fg: ScreenColor::Default,
        bg: ScreenColor::Default,
        attributes: 0,
    };
}

/// A read-only view of a [`Terminal`]'s screen (or of its scrollback, when
/// [`Terminal::set_scrollback`] shows some): its size, cells with their
/// clusters resolved, the cursor and the input modes the program set.
#[derive(Clone, Copy)]
pub struct Screen<'a> {
    terminal: &'a Terminal,
}

impl fmt::Debug for Screen<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (rows, columns) = self.size();
        f.debug_struct("Screen")
            .field("rows", &rows)
            .field("columns", &columns)
            .field("cursor", &self.cursor())
            .field("scrollback", &self.scrollback())
            .finish_non_exhaustive()
    }
}

impl<'a> Screen<'a> {
    fn vt(&self) -> &'a vt100::Screen {
        self.terminal.parser.screen()
    }

    /// The size, as (rows, columns).
    pub fn size(&self) -> (u16, u16) {
        self.vt().size()
    }

    /// The cursor. While the scrollback is shown it is where it is on the
    /// live screen.
    pub fn cursor(&self) -> Cursor {
        let screen = self.vt();
        let (row, column) = screen.cursor_position();
        Cursor {
            row,
            column,
            visible: !screen.hide_cursor(),
        }
    }

    /// Row `row`'s cells, from the left, one for each column.
    pub fn row(&self, row: u16) -> Vec<ScreenCell<'a>> {
        let screen = self.vt();
        let columns = screen.size().1;
        let mut out: Vec<ScreenCell<'a>> = Vec::with_capacity(usize::from(columns));
        let filler = |x: u16| {
            screen
                .cell(row, x)
                .is_some_and(|cell| cell.contents().contains(FILLER))
        };
        let mut x = 0;
        while x < columns {
            let Some(cell) = screen.cell(row, x) else {
                out.push(ScreenCell::BLANK);
                x += 1;
                continue;
            };
            x += 1;
            if cell.is_wide_continuation() {
                out.push(ScreenCell::of(cell, "", 0));
                continue;
            }
            let native = if cell.is_wide() { 2 } else { 1 };
            let contents = cell.contents();
            if let Some(id) = contents.chars().find_map(marker) {
                let text = self.terminal.clusters.get(id).map_or("", String::as_str);
                let lead = out.len();
                out.push(ScreenCell::of(cell, text, native));
                if native == 2 && x < columns {
                    if let Some(next) = screen.cell(row, x) {
                        out.push(ScreenCell::of(next, "", 0));
                    }
                    x += 1;
                }
                // The filler cells after it make up rich's width.
                while x < columns && filler(x) {
                    let next = screen.cell(row, x).expect("a filler cell");
                    out.push(ScreenCell::of(next, "", 0));
                    out[lead].width = out[lead].width.saturating_add(1);
                    x += 1;
                }
                continue;
            }
            out.push(if contents.contains(FILLER) {
                // Its cluster was overwritten: a blank cell.
                ScreenCell::of(cell, " ", 1)
            } else if cell.has_contents() {
                ScreenCell::of(cell, contents, native)
            } else {
                ScreenCell::of(cell, " ", 1)
            });
        }
        out
    }

    /// The cell at `row` and `column` (see [`row`](Self::row)); `None`
    /// outside the screen.
    pub fn cell(&self, row: u16, column: u16) -> Option<ScreenCell<'a>> {
        let (rows, columns) = self.size();
        if row >= rows || column >= columns {
            return None;
        }
        self.row(row).get(usize::from(column)).copied()
    }

    /// The screen's text, rows joined by line breaks, trailing blanks
    /// dropped, each cluster whole.
    pub fn contents(&self) -> String {
        let text = self.vt().contents();
        if !text.chars().any(|c| c == FILLER || marker(c).is_some()) {
            return text;
        }
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match marker(c) {
                // The first character is already there, before the marker.
                Some(id) => out.extend(
                    self.terminal
                        .clusters
                        .get(id)
                        .into_iter()
                        .flat_map(|s| s.chars().skip(1)),
                ),
                None if c == FILLER => {}
                None => out.push(c),
            }
        }
        out
    }

    /// Whether the alternate screen is shown.
    pub fn alternate_screen(&self) -> bool {
        self.vt().alternate_screen()
    }

    /// Whether the cursor keys are in application mode (DECCKM): `ESC O A`
    /// rather than `ESC [ A` for Up.
    pub fn application_cursor(&self) -> bool {
        self.vt().application_cursor()
    }

    /// Whether the keypad is in application mode (DECKPAM).
    pub fn application_keypad(&self) -> bool {
        self.vt().application_keypad()
    }

    /// Whether the program asked for pastes to be bracketed (mode 2004).
    pub fn bracketed_paste(&self) -> bool {
        self.vt().bracketed_paste()
    }

    /// Which mouse events the program asked for.
    pub fn mouse_mode(&self) -> MouseMode {
        match self.vt().mouse_protocol_mode() {
            vt100::MouseProtocolMode::None => MouseMode::None,
            vt100::MouseProtocolMode::Press => MouseMode::Press,
            vt100::MouseProtocolMode::PressRelease => MouseMode::PressRelease,
            vt100::MouseProtocolMode::ButtonMotion => MouseMode::ButtonMotion,
            vt100::MouseProtocolMode::AnyMotion => MouseMode::AnyMotion,
        }
    }

    /// How the program asked for mouse reports to be written.
    pub fn mouse_encoding(&self) -> MouseEncoding {
        match self.vt().mouse_protocol_encoding() {
            vt100::MouseProtocolEncoding::Default => MouseEncoding::Default,
            vt100::MouseProtocolEncoding::Utf8 => MouseEncoding::Utf8,
            vt100::MouseProtocolEncoding::Sgr => MouseEncoding::Sgr,
        }
    }

    /// How many rows back into the scrollback the view is: 0 at the live
    /// screen.
    pub fn scrollback(&self) -> usize {
        self.vt().scrollback()
    }
}

/// A vt100 parser that keeps each grapheme cluster in one cell of the width
/// rich gives it.
///
/// ```
/// use rich_record::terminal::Terminal;
///
/// let mut terminal = Terminal::new(2, 20);
/// terminal.process("\x1b[1mhi\x1b[0m 👩\u{200d}👧".as_bytes())?;
/// let screen = terminal.screen();
/// assert_eq!(screen.contents(), "hi 👩\u{200d}👧");
/// let row = screen.row(0);
/// assert!(row[0].bold());
/// assert_eq!((row[3].text(), row[3].width()), ("👩\u{200d}👧", 2));
/// assert!(row[4].is_continuation());
/// // A program asking where the cursor is gets an answer.
/// terminal.process(b"\x1b[6n")?;
/// assert_eq!(terminal.take_replies(), b"\x1b[1;6R");
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Terminal {
    parser: vt100::Parser,
    mode: Mode,
    /// Bytes of a character split across reads.
    partial: Vec<u8>,
    /// Bytes for the parser, not yet sent.
    out: Vec<u8>,
    cluster: Option<Cluster>,
    /// Interned clusters: a marker's index into this names its cluster.
    /// Never reused, so a cell still on screen keeps its text.
    clusters: Vec<String>,
    ids: HashMap<String, usize>,
    capacity: usize,
    /// Why vt100 panicked, once it has: the terminal takes no more input.
    broken: Option<String>,
    /// The CSI sequence being read, after `ESC [`.
    csi: Vec<u8>,
    /// That sequence's first parameter, read whole however long it is.
    count: Count,
    /// Answers to the program's queries, not yet sent to it.
    replies: Vec<u8>,
    /// The string sequence being read: its introducer (`]`, `P`, `_`,
    /// `X`, `^`) and body, unless it grew past [`MAX_STRING`].
    string: Vec<u8>,
    string_kind: u8,
    string_dropped: bool,
    graphics: Graphics,
    keyboard: Keyboard,
    /// Whether the kitty keyboard protocol is reported to the program.
    kitty_keyboard: bool,
    /// Whether a synchronized update is open.
    synchronized: bool,
    /// Whether images are followed (decoded and kept).
    images: bool,
}

impl fmt::Debug for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (rows, columns) = self.parser.screen().size();
        f.debug_struct("Terminal")
            .field("rows", &rows)
            .field("columns", &columns)
            .field("keyboard_flags", &self.keyboard_flags())
            .field("images", &self.images)
            .field("error", &self.broken)
            .finish_non_exhaustive()
    }
}

/// The first parameter of a CSI sequence, followed as its bytes arrive.
#[derive(Clone, Copy, Debug, Default)]
struct Count {
    value: u32,
    /// Another parameter has begun.
    ended: bool,
    /// A private or intermediate byte makes it another sequence.
    other: bool,
}

impl Count {
    fn read(&mut self, byte: u8) {
        match byte {
            b'0'..=b'9' if !self.ended => {
                self.value = self
                    .value
                    .saturating_mul(10)
                    .saturating_add(u32::from(byte - b'0'));
            }
            b';' | b':' => self.ended = true,
            0x20..=0x2f | 0x3c..=0x3f => self.other = true,
            // Controls inside the sequence are no part of it.
            _ => {}
        }
    }
}

/// The message a caught panic carried.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".into())
}

impl Terminal {
    /// A terminal of `rows` x `columns` cells, with no scrollback.
    pub fn new(rows: u16, columns: u16) -> Terminal {
        Terminal::with_scrollback(rows, columns, 0)
    }

    /// A terminal that keeps up to `scrollback` rows that scrolled off its
    /// top, for [`set_scrollback`](Self::set_scrollback) to show again.
    pub fn with_scrollback(rows: u16, columns: u16, scrollback: usize) -> Terminal {
        Terminal {
            parser: vt100::Parser::new(rows, columns, scrollback),
            mode: Mode::Ground,
            partial: Vec::new(),
            out: Vec::new(),
            cluster: None,
            clusters: Vec::new(),
            ids: HashMap::new(),
            capacity: MARKERS,
            broken: None,
            csi: Vec::new(),
            count: Count::default(),
            replies: Vec::new(),
            string: Vec::new(),
            string_kind: 0,
            string_dropped: false,
            graphics: Graphics::default(),
            keyboard: Keyboard::default(),
            kitty_keyboard: false,
            synchronized: false,
            images: true,
        }
    }

    /// Follow the images a program draws (Kitty, Sixel, iTerm2): on by
    /// default, so [`snapshot`](Self::snapshot)s show them. Off, image
    /// sequences are read and dropped, nothing is decoded or kept, and the
    /// cursor stays where it was: for a front end that does not draw
    /// images.
    pub fn set_images(&mut self, on: bool) {
        self.images = on;
        if !on {
            self.graphics.reset();
        }
    }

    /// Report the kitty keyboard protocol to the program: answer its query
    /// (`CSI ? u`) with the flags in force, so a program that asks turns
    /// the protocol on. Off by default: the query goes unanswered, as by a
    /// terminal without the protocol, and [`keyboard_flags`](Self::keyboard_flags)
    /// stays 0 whatever the program pushes.
    pub fn set_kitty_keyboard(&mut self, on: bool) {
        self.kitty_keyboard = on;
    }

    /// The kitty keyboard protocol's flags the program has in force on the
    /// screen it shows; none unless
    /// [`set_kitty_keyboard`](Self::set_kitty_keyboard) is on.
    pub fn keyboard_flags(&self) -> KeyboardFlags {
        if !self.kitty_keyboard {
            return KeyboardFlags::NONE;
        }
        KeyboardFlags::from_bits(self.stack().last().copied().unwrap_or(0))
    }

    /// Whether the program asked for pastes to be bracketed (mode 2004).
    #[cfg(feature = "record")]
    pub(crate) fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    fn stack(&self) -> &Vec<u8> {
        if self.parser.screen().alternate_screen() {
            &self.keyboard.alternate
        } else {
            &self.keyboard.main
        }
    }

    fn stack_mut(&mut self) -> &mut Vec<u8> {
        if self.parser.screen().alternate_screen() {
            &mut self.keyboard.alternate
        } else {
            &mut self.keyboard.main
        }
    }

    /// Whether the program has a synchronized update (mode 2026) open: the
    /// screen is between frames.
    pub fn in_synchronized_update(&self) -> bool {
        self.synchronized
    }

    /// Run `f`, turning a panic in vt100 into an error. vt100 panics on some
    /// input (a resize that cuts a wide character at the right edge); after one
    /// its screen cannot be trusted, so every later call fails too.
    fn guard<T>(&mut self, what: &str, f: impl FnOnce(&mut Self) -> T) -> std::io::Result<T> {
        if let Some(message) = &self.broken {
            return Err(std::io::Error::other(message.clone()));
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self))) {
            Ok(value) => Ok(value),
            Err(payload) => {
                let message = format!(
                    "the terminal emulator failed while {what}: {}",
                    panic_message(payload.as_ref())
                );
                self.broken = Some(message.clone());
                Err(std::io::Error::other(message))
            }
        }
    }

    /// Why the emulator failed, if it has.
    pub fn error(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Feed the program's output to the emulator. Fails when vt100 panics.
    pub fn process(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.guard("processing output", |terminal| terminal.feed(bytes))
    }

    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match self.mode {
                Mode::Ground => self.ground(byte),
                Mode::Escape => {
                    self.mode = match byte {
                        b'[' => {
                            self.csi.clear();
                            self.count = Count::default();
                            Mode::Csi
                        }
                        b']' | b'P' | b'X' | b'^' | b'_' => {
                            // Held back until it ends: an image goes to
                            // the graphics, anything else on to vt100.
                            self.out.pop();
                            self.string.clear();
                            self.string_kind = byte;
                            // Without images, an APC or DCS (Kitty's and
                            // Sixel's) is read and dropped unkept: vt100
                            // passes over both.
                            self.string_dropped = !self.images && matches!(byte, b'_' | b'P');
                            self.mode = Mode::Text;
                            continue;
                        }
                        0x20..=0x2f => Mode::EscapeIntermediate,
                        0x1b => Mode::Escape,
                        b'c' => {
                            // RIS: a full reset.
                            self.graphics.reset();
                            self.keyboard = Keyboard::default();
                            self.synchronized = false;
                            Mode::Ground
                        }
                        _ => Mode::Ground,
                    };
                    self.out.push(byte);
                }
                Mode::EscapeIntermediate => {
                    self.mode = match byte {
                        0x20..=0x2f => Mode::EscapeIntermediate,
                        0x1b => Mode::Escape,
                        // The final byte, or CAN and SUB, which cancel.
                        0x30..=0x7e | 0x18 | 0x1a => Mode::Ground,
                        // Other controls run inside the sequence.
                        _ => Mode::EscapeIntermediate,
                    };
                    self.out.push(byte);
                }
                Mode::Csi => {
                    self.count.read(byte);
                    match byte {
                        0x40..=0x7e => {
                            self.mode = Mode::Ground;
                            self.answer(byte);
                            self.bound(byte);
                            self.csi.clear();
                        }
                        // As in vt100's parser: ESC starts another sequence,
                        // and CAN and SUB cancel this one.
                        0x1b => {
                            self.mode = Mode::Escape;
                            self.csi.clear();
                        }
                        0x18 | 0x1a => {
                            self.mode = Mode::Ground;
                            self.csi.clear();
                        }
                        _ if self.csi.len() < MAX_CSI => self.csi.push(byte),
                        // Too long for a query: what is kept matches none.
                        _ => {}
                    }
                    self.out.push(byte);
                }
                Mode::Text => match byte {
                    0x07 => self.end_string(b"\x07"),
                    0x1b => self.mode = Mode::TextEscape,
                    _ => self.keep(&[byte]),
                },
                Mode::TextEscape => {
                    if byte == b'\\' {
                        self.end_string(b"\x1b\\");
                    } else {
                        self.keep(&[0x1b, byte]);
                        self.mode = Mode::Text;
                    }
                }
            }
        }
        self.flush();
    }

    /// Keep `bytes` of the string sequence being read, unless it is too
    /// long, when it is dropped whole.
    fn keep(&mut self, bytes: &[u8]) {
        if self.string_dropped {
            return;
        }
        if self.string.len() + bytes.len() > MAX_STRING {
            self.string_dropped = true;
            self.string = Vec::new();
            return;
        }
        self.string.extend_from_slice(bytes);
        if !self.images
            && self.string_kind == b']'
            && self.string.len() >= ITERM_FILE.len()
            && self.string.starts_with(ITERM_FILE)
        {
            // An iTerm2 image, dropped as it comes.
            self.string_dropped = true;
            self.string = Vec::new();
        }
    }

    /// The string sequence ended with `terminator`: an image is drawn, and
    /// anything else passed on to vt100 as it came.
    fn end_string(&mut self, terminator: &[u8]) {
        self.mode = Mode::Ground;
        self.cluster = None;
        if self.string_dropped {
            return;
        }
        let body = std::mem::take(&mut self.string);
        // The cursor where the image goes: vt100 has had all before it.
        self.flush();
        let screen = self.parser.screen();
        let handled = match self.string_kind {
            b'_' => self.graphics.apc(&body, screen),
            b'P' => self.graphics.dcs(&body, screen),
            b']' => self.graphics.osc(&body, screen),
            _ => None,
        };
        match handled {
            Some(Some(moved)) => {
                if moved.down > 0 {
                    self.out
                        .extend_from_slice(format!("\x1b[{}B", moved.down).as_bytes());
                }
                if moved.right > 0 {
                    self.out
                        .extend_from_slice(format!("\x1b[{}C", moved.right).as_bytes());
                }
            }
            Some(None) => {}
            None => {
                self.out.push(0x1b);
                self.out.push(self.string_kind);
                self.out.extend_from_slice(&body);
                self.out.extend_from_slice(terminator);
            }
        }
        // Reuse the buffer, unless an image made it large.
        if body.capacity() <= 64 * 1024 {
            self.string = body;
            self.string.clear();
        }
    }

    /// Bring the count of the CSI sequence `last` ends down to the
    /// screen's size, where vt100 0.16 repeats the work for each one:
    /// inserting characters (ICH) and lines (IL), and scrolling down (SD).
    /// Past that size every count does the same. The sequence is with
    /// vt100 already but for `last`, so it is cancelled and sent again.
    fn bound(&mut self, last: u8) {
        let (rows, columns) = self.parser.screen().size();
        let most = match last {
            b'@' => columns,
            b'L' | b'T' => rows,
            _ => return,
        };
        let Count { value, other, .. } = self.count;
        if !other && value > u32::from(most) {
            self.out.push(0x18);
            self.out
                .extend_from_slice(format!("\x1b[{most}").as_bytes());
        }
    }

    /// Follow the modes and flags of the CSI sequence `last` ends: the
    /// kitty keyboard protocol's stack, synchronized updates, and what
    /// removes placed images (clearing the screen, switching screens).
    fn follow(&mut self, last: u8) {
        let csi = std::mem::take(&mut self.csi);
        let number = |text: &[u8]| -> Option<u32> { std::str::from_utf8(text).ok()?.parse().ok() };
        match (last, csi.first()) {
            (b'u', Some(b'>')) => {
                // vt100 has had what came before: the screen is current.
                self.flush();
                let flags = number(&csi[1..]).unwrap_or(0) as u8;
                let stack = self.stack_mut();
                if stack.len() >= MAX_KEYBOARD_STACK {
                    stack.remove(1);
                }
                stack.push(flags & 31);
            }
            (b'u', Some(b'<')) => {
                self.flush();
                let count = number(&csi[1..]).unwrap_or(1).max(1) as usize;
                let stack = self.stack_mut();
                let keep = stack.len().saturating_sub(count).max(1);
                stack.truncate(keep);
                if keep == 1 && count >= 1 {
                    stack[0] = 0;
                }
            }
            (b'u', Some(b'=')) => {
                self.flush();
                let text = &csi[1..];
                let mut parts = text.split(|b| *b == b';');
                let flags = parts.next().and_then(number).unwrap_or(0) as u8 & 31;
                let mode = parts.next().and_then(number).unwrap_or(1);
                let top = self.stack_mut().last_mut().expect("a base entry");
                *top = match mode {
                    2 => *top | flags,
                    3 => *top & !flags,
                    _ => flags,
                };
            }
            (b'h' | b'l', Some(b'?')) => {
                for mode in csi[1..].split(|b| *b == b';').filter_map(number) {
                    match mode {
                        2026 => self.synchronized = last == b'h',
                        47 | 1047 | 1049 => self.graphics.clear(),
                        _ => {}
                    }
                }
            }
            (b'J', _) if matches!(number(&csi), Some(2 | 3)) => self.graphics.clear(),
            (b'J' | b'K' | b'X', _) if self.graphics.has_cell_overlays() => {
                // Flush the prefix (the CSI final byte is appended by feed)
                // so this erase uses the cursor after all preceding writes.
                self.flush();
                let (row, column) = self.parser.screen().cursor_position();
                let (rows, cols) = self.parser.screen().size();
                let n = number(&csi).unwrap_or(0);
                match (last, n) {
                    (b'X', n) => self.graphics.erase_cells(
                        row,
                        column
                            ..column
                                .saturating_add(n.max(1).min(u32::from(cols)) as u16)
                                .min(cols),
                    ),
                    (b'K', 0) => self.graphics.erase_cells(row, column..cols),
                    (b'K', 1) => self
                        .graphics
                        .erase_cells(row, 0..column.saturating_add(1).min(cols)),
                    (b'K', 2) => self.graphics.erase_cells(row, 0..cols),
                    (b'J', 0) => {
                        self.graphics.erase_cells(row, column..cols);
                        for y in row.saturating_add(1)..rows {
                            self.graphics.erase_cells(y, 0..cols);
                        }
                    }
                    (b'J', 1) => {
                        for y in 0..row {
                            self.graphics.erase_cells(y, 0..cols);
                        }
                        self.graphics
                            .erase_cells(row, 0..column.saturating_add(1).min(cols));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        self.csi = csi;
    }

    /// Answer the CSI query that `last` ends, if it is one a program waits
    /// on. Primary device attributes: a session asks for them after the
    /// kitty keyboard query, and would wait two seconds without an answer.
    /// Not answering the kitty query itself says it is unsupported, unless
    /// [`set_kitty_keyboard`](Self::set_kitty_keyboard) is on. And
    /// DECRQM for synchronized output (mode 2026), which the session asks
    /// first: recognised and reset, so recorded programs write each frame
    /// as one synchronized update, as on the terminals that have it. vt100
    /// passes over the mode's set and reset, and a frame arrives in one
    /// write anyway, so the screen is the same either way. And the cursor
    /// position report (`CSI 6 n`, DEC's `CSI ? 6 n`), which a program
    /// would otherwise wait on until its own timeout. Other modes' reports
    /// go unanswered.
    fn answer(&mut self, last: u8) {
        self.follow(last);
        let computed = match (last, self.csi.as_slice()) {
            (b'u', b"?") if self.kitty_keyboard => {
                self.flush();
                Some(format!("\x1b[?{}u", self.keyboard_flags().bits()))
            }
            (b'n', b"6" | b"?6") => {
                // vt100 has had what came before: the cursor is current.
                self.flush();
                let screen = self.parser.screen();
                let (row, column) = screen.cursor_position();
                let column = column.min(screen.size().1.saturating_sub(1));
                let dec = if self.csi.first() == Some(&b'?') {
                    "?"
                } else {
                    ""
                };
                Some(format!("\x1b[{dec}{};{}R", row + 1, column + 1))
            }
            _ => None,
        };
        let reply: &[u8] = match (last, self.csi.as_slice(), &computed) {
            // A VT220 with no extensions, as xterm answers by default.
            (b'c', b"" | b"0", _) => b"\x1b[?62c",
            (b'p', b"?2026$", _) => b"\x1b[?2026;2$y",
            (_, _, Some(reply)) => reply.as_bytes(),
            _ => return,
        };
        if self.replies.len() + reply.len() <= MAX_REPLIES {
            self.replies.extend_from_slice(reply);
        }
    }

    /// The answers to queries the program made, to send back to it. Up to
    /// 4 KiB of them are kept until taken; more are dropped.
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.replies)
    }

    fn flush(&mut self) {
        if !self.out.is_empty() {
            self.parser.process(&self.out);
            self.out.clear();
        }
    }

    fn ground(&mut self, byte: u8) {
        if self.partial.is_empty() && byte < 0x80 && !(0x20..0x7f).contains(&byte) {
            // Controls and escapes move the cursor or print elsewhere:
            // nothing after them joins the cell before.
            self.cluster = None;
            if byte == 0x1b {
                self.mode = Mode::Escape;
            }
            self.out.push(byte);
            return;
        }
        self.partial.push(byte);
        match std::str::from_utf8(&self.partial) {
            Ok(text) => {
                let c = text.chars().next().expect("one character");
                self.partial.clear();
                self.char(c);
            }
            Err(e) => {
                let Some(invalid) = e.error_len() else {
                    // A character still to be read whole.
                    return;
                };
                self.cluster = None;
                self.out.extend(self.partial.drain(..invalid));
                // The byte that showed the ones before it invalid starts
                // anew: it can begin a character, or be an escape.
                if let Some(byte) = self.partial.pop() {
                    self.ground(byte);
                }
            }
        }
    }

    fn char(&mut self, c: char) {
        let width = c.width();
        if let Some(cluster) = &self.cluster {
            let first = cluster.text.chars().next();
            let continues = width == Some(0)
                || cluster.text.ends_with(ZWJ)
                || modifier(c)
                || (regional(c) && first.is_some_and(regional) && cluster.chars == 1);
            if continues && self.extend(c) {
                return;
            }
        }
        // A character wider than the whole screen fits on no row, and vt100
        // panics on it: a one-column screen's wide character, or U+17D8,
        // three cells, on two columns. `?` stands for it.
        let columns = usize::from(self.parser.screen().size().1);
        let (c, width) = match width {
            Some(cells) if cells > columns => ('?', Some(1)),
            _ => (c, width),
        };
        push(&mut self.out, c);
        if let Some(width) = width.filter(|&width| width > 0)
            && self.graphics.has_cell_overlays()
        {
            // After vt100 consumes the character its cursor also accounts for
            // wrapping. Only overlays pay this flush; ordinary text stays batched.
            self.flush();
            let (row, column) = self.parser.screen().cursor_position();
            self.graphics
                .erase_cells(row, column.saturating_sub(width as u16)..column);
        }
        self.cluster = match width {
            Some(native) if native > 0 => Some(Cluster {
                text: c.to_string(),
                chars: 1,
                native,
                cells: native,
                at: None,
            }),
            _ => None,
        };
    }

    /// Add `c` to the current cluster. False when it cannot be (the cursor
    /// moved, the line is too short, or the markers are all taken); the
    /// caller then prints `c` as vt100 would.
    fn extend(&mut self, c: char) -> bool {
        let cluster = self.cluster.as_ref().expect("cluster");
        if cluster.chars >= MAX_CLUSTER_CHARS {
            self.cluster = None;
            return false;
        }
        let mut text = cluster.text.clone();
        text.push(c);
        let cells = rich::cells::cell_len(&text).max(cluster.native);
        if cluster.at.is_none() && c.width() == Some(0) && cells == cluster.cells {
            push(&mut self.out, c);
            let cluster = self.cluster.as_mut().expect("cluster");
            cluster.text = text;
            cluster.chars += 1;
            return true;
        }
        self.flush();
        let (row, column) = self.parser.screen().cursor_position();
        let columns = self.parser.screen().size().1;
        let cluster = self.cluster.as_ref().expect("cluster");
        let start = match cluster.at {
            Some((at_row, start))
                if at_row == row && start as usize + cluster.cells == column as usize =>
            {
                start
            }
            Some(_) => {
                self.cluster = None;
                return false;
            }
            None => match column.checked_sub(cluster.cells as u16) {
                Some(start) => start,
                None => {
                    self.cluster = None;
                    return false;
                }
            },
        };
        if start as usize + cells > columns as usize {
            self.cluster = None;
            return false;
        }
        let Some(id) = self.intern(&text) else {
            self.cluster = None;
            return false;
        };
        self.graphics
            .erase_cells(row, start..start.saturating_add(cells as u16));
        let back = column - start;
        if back > 0 {
            self.out
                .extend_from_slice(format!("\x1b[{back}D").as_bytes());
        }
        let cluster = self.cluster.as_mut().expect("cluster");
        let first = cluster.text.chars().next().expect("a first character");
        push(&mut self.out, first);
        push(
            &mut self.out,
            char::from_u32(MARKER_FIRST + id as u32).expect("marker"),
        );
        for _ in cluster.native..cells {
            push(&mut self.out, FILLER);
        }
        cluster.text = text;
        cluster.chars += 1;
        cluster.cells = cells;
        cluster.at = Some((row, start));
        true
    }

    fn intern(&mut self, text: &str) -> Option<usize> {
        if let Some(&id) = self.ids.get(text) {
            return Some(id);
        }
        if self.clusters.len() >= self.capacity {
            return None;
        }
        self.clusters.push(text.to_string());
        self.ids.insert(text.to_string(), self.clusters.len() - 1);
        Some(self.clusters.len() - 1)
    }

    /// Resize the screen. Fails when vt100 panics.
    pub fn set_size(&mut self, rows: u16, columns: u16) -> std::io::Result<()> {
        self.guard("resizing", |terminal| {
            terminal.cluster = None;
            terminal.parser.screen_mut().set_size(rows, columns);
        })
    }

    /// The screen's text (see [`Screen::contents`]).
    #[cfg(any(test, feature = "record"))]
    pub(crate) fn contents(&self) -> String {
        self.screen().contents()
    }

    /// The screen, read through a view that resolves each cluster's cells.
    pub fn screen(&self) -> Screen<'_> {
        Screen { terminal: self }
    }

    /// Show the screen `rows` rows back into the scrollback (0: the live
    /// screen), as far as the scrollback goes: [`screen`](Self::screen)'s
    /// cells are then read from there.
    pub fn set_scrollback(&mut self, rows: usize) {
        self.parser.screen_mut().set_scrollback(rows);
    }

    /// The screen as a [`Snapshot`], drawn in `theme`, with the images the
    /// program drew.
    pub fn snapshot(&self, theme: &Theme) -> Snapshot {
        let mut snapshot = Snapshot::read(&self.screen(), theme);
        let (images, placeholders) = self.graphics.tiles(self.parser.screen());
        for (x, y) in placeholders {
            // The image shows there; the text is blank.
            if let Some(cell) = snapshot
                .rows
                .get_mut(usize::from(y))
                .and_then(|row| row.get_mut(usize::from(x)))
            {
                cell.text = " ".into();
                cell.underline = false;
            }
        }
        snapshot.images = images;
        snapshot
    }
}

fn push(out: &mut Vec<u8>, c: char) {
    let mut buffer = [0; 4];
    out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor_at(terminal: &Terminal) -> (u16, u16) {
        let cursor = terminal.screen().cursor();
        (cursor.row, cursor.column)
    }

    fn screen(bytes: &str, columns: u16) -> (Terminal, Snapshot) {
        let mut terminal = Terminal::new(2, columns);
        terminal.process(bytes.as_bytes()).unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        (terminal, snapshot)
    }

    /// The row's cells, without continuations.
    fn cells(snapshot: &Snapshot) -> Vec<(&str, u8)> {
        snapshot.rows[0]
            .iter()
            .filter(|cell| !cell.is_continuation())
            .map(|cell| (cell.text.as_str(), cell.width))
            .collect()
    }

    #[test]
    fn the_cursor_position_is_reported() {
        let mut terminal = Terminal::new(3, 10);
        terminal.process(b"ab\r\ncd\x1b[6n").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[2;3R");
        // DEC's form, and split across reads.
        terminal.process(b"\x1b[3;9H\x1b[?").unwrap();
        terminal.process(b"6n").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?3;9R");
        // Past the last column (a wrap pending), the last column.
        terminal.process(b"\x1b[1;1H0123456789\x1b[6n").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[1;10R");
    }

    #[test]
    fn device_attribute_queries_are_answered_and_nothing_else() {
        let mut terminal = Terminal::new(2, 10);
        // crossterm's kitty keyboard probe: the kitty query, then DA1.
        terminal.process(b"\x1b[?u\x1b[c").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?62c");
        assert!(terminal.take_replies().is_empty());
        terminal.process(b"\x1b[0c\x1b[>c\x1b[5n\x1b[31mx").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?62c");
        // Split across reads.
        terminal.process(b"\x1b[").unwrap();
        terminal.process(b"c").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?62c");
    }

    #[test]
    fn answers_nobody_takes_are_capped() {
        let mut terminal = Terminal::new(2, 10);
        for _ in 0..64 {
            terminal.process(&b"\x1b[c".repeat(1024)).unwrap();
        }
        assert!(
            terminal.replies.len() <= MAX_REPLIES,
            "{}",
            terminal.replies.len()
        );
        // Whole answers only, and once taken, answers come again.
        assert!(
            terminal
                .take_replies()
                .chunks(6)
                .all(|reply| reply == b"\x1b[?62c")
        );
        terminal.process(b"\x1b[c").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?62c");
    }

    #[test]
    fn a_query_after_a_sequence_cut_off_is_answered() {
        // ESC starts a new sequence, and CAN and SUB cancel one, as vt100
        // reads them: the query after is the program's.
        for bytes in [
            &b"\x1b[1\x1b[c"[..],
            b"\x1b[?2026\x18\x1b[c",
            b"\x1b[1;\x1a\x1b[c",
        ] {
            let mut terminal = Terminal::new(2, 10);
            terminal.process(bytes).unwrap();
            assert_eq!(terminal.take_replies(), b"\x1b[?62c", "{bytes:?}");
        }
        // Cancelled, what follows is text, not the rest of a query.
        let mut terminal = Terminal::new(2, 10);
        terminal.process(b"\x1b[\x18c").unwrap();
        assert!(terminal.take_replies().is_empty());
        assert_eq!(terminal.contents(), "c");
    }

    #[test]
    fn a_sequence_that_never_ends_keeps_little() {
        let mut terminal = Terminal::new(2, 10);
        terminal.process(b"\x1b[").unwrap();
        for _ in 0..16 {
            terminal.process(&[b'1'; 64 * 1024]).unwrap();
        }
        assert!(
            terminal.csi.capacity() <= MAX_CSI,
            "{}",
            terminal.csi.capacity()
        );
        // It still ends at its final byte, and is no query.
        terminal.process(b"c\x1b[c").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?62c");
    }

    #[test]
    fn synchronized_output_is_reported_and_its_updates_change_nothing() {
        let mut terminal = Terminal::new(2, 10);
        // The session's start-up query: DECRQM for mode 2026, the kitty
        // query, then DA1, answered in that order.
        terminal.process(b"\x1b[?2026$p\x1b[?u\x1b[c").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?2026;2$y\x1b[?62c");
        // Other modes' reports, and an ANSI-mode DECRQM, are not answered.
        terminal.process(b"\x1b[?2004$p\x1b[2026$p").unwrap();
        assert!(terminal.take_replies().is_empty());
        // An update shows what it holds, as it would without one.
        let (plain, _) = screen("ab", 10);
        terminal.process(b"\x1b[?2026hab\x1b[?2026l").unwrap();
        assert_eq!(terminal.contents(), plain.contents());
        // Split across reads, and inside an update.
        terminal.process(b"\x1b[?2026h\x1b[?20").unwrap();
        terminal.process(b"26$p\x1b[?2026l").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?2026;2$y");
        assert_eq!(terminal.contents(), plain.contents());
    }

    /// A PNG of `width` x `height` pixels of `colour`, base64.
    fn png64(width: u32, height: u32, colour: [u8; 4]) -> String {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            let pixels: Vec<u8> = (0..width * height).flat_map(|_| colour).collect();
            writer.write_image_data(&pixels).unwrap();
        }
        base64(&out)
    }

    fn base64(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..=chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
            for _ in chunk.len()..3 {
                out.push('=');
            }
        }
        out
    }

    /// The tiles' cells: (column, row, columns, rows).
    fn placed(snapshot: &Snapshot) -> Vec<(u16, u16, u16, u16)> {
        snapshot
            .images
            .iter()
            .map(|t| (t.column, t.row, t.columns, t.rows))
            .collect()
    }

    #[test]
    fn kitty_images_are_placed_at_the_cursor_and_deleted() {
        let mut terminal = Terminal::new(4, 10);
        let data = png64(16, 32, [255, 0, 0, 255]);
        // Sent in two chunks, as programs split a large image.
        let (first, rest) = data.split_at(10);
        terminal
            .process(
                format!(
                    "x\x1b_Ga=T,f=100,i=5,c=2,r=2,q=2,m=1;{first}\x1b\\\x1b_Gm=0;{rest}\x1b\\y"
                )
                .as_bytes(),
            )
            .unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        assert_eq!(placed(&snapshot), [(1, 0, 2, 1), (1, 1, 2, 1)]);
        // The image's halves, top and bottom.
        assert_eq!(snapshot.images[0].source, [0.0, 0.0, 16.0, 16.0]);
        assert_eq!(snapshot.images[1].source, [0.0, 16.0, 16.0, 16.0]);
        assert_eq!(
            snapshot.images[0].image.pixels().unwrap()[..4],
            [255, 0, 0, 255]
        );
        // The cursor moved past the image, on its last row.
        assert_eq!(cursor_at(&terminal), (1, 4));
        // Nothing reached vt100's screen, and nothing was answered.
        assert_eq!(terminal.contents(), "x\n   y");
        assert!(terminal.take_replies().is_empty());
        // Placed again with C=1 under the same placement: moved, not added.
        terminal
            .process(b"\x1b[3;1H\x1b_Ga=p,i=5,c=1,r=1,C=1\x1b\\")
            .unwrap();
        assert_eq!(
            placed(&terminal.snapshot(&Theme::default())),
            [(0, 2, 1, 1)]
        );
        assert_eq!(cursor_at(&terminal), (2, 0));
        terminal.process(b"\x1b_Ga=d,d=i,i=5\x1b\\").unwrap();
        assert!(terminal.snapshot(&Theme::default()).images.is_empty());
    }

    #[test]
    fn kitty_raw_pixels_compressed_or_not() {
        let rgb: Vec<u8> = (0..4).flat_map(|_| [0u8, 0, 255]).collect();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut zlib, &rgb).unwrap();
        let compressed = base64(&zlib.finish().unwrap());
        for (keys, data) in [
            ("f=24,s=2,v=2", base64(&rgb)),
            ("f=24,s=2,v=2,o=z", compressed),
        ] {
            let mut terminal = Terminal::new(2, 4);
            terminal
                .process(format!("\x1b_Ga=T,i=1,{keys};{data}\x1b\\").as_bytes())
                .unwrap();
            let snapshot = terminal.snapshot(&Theme::default());
            assert_eq!(placed(&snapshot), [(0, 0, 1, 1)], "{keys}");
            let pixels = snapshot.images[0].image.pixels().unwrap();
            assert_eq!(pixels[..4], [0, 0, 255, 255], "{keys}");
        }
        // Data that does not match its size shows nothing.
        let mut terminal = Terminal::new(2, 4);
        terminal
            .process(format!("\x1b_Ga=T,i=1,f=24,s=3,v=2;{}\x1b\\", base64(&rgb)).as_bytes())
            .unwrap();
        assert!(terminal.snapshot(&Theme::default()).images.is_empty());
    }

    #[test]
    fn kitty_placeholder_cells_show_their_image() {
        // As rs-rich-art draws one: a virtual placement of 2x2 cells, then
        // placeholder cells in the colour that names image 7.
        let mut terminal = Terminal::new(3, 6);
        let data = png64(16, 32, [0, 255, 0, 255]);
        let cell = |row: char, column: char| format!("\u{10EEEE}{row}{column}");
        let (r0, r1, c0, c1) = ('\u{0305}', '\u{030D}', '\u{0305}', '\u{030D}');
        terminal
            .process(
                format!(
                    "\x1b_Ga=T,U=1,f=100,t=d,i=7,c=2,r=2,q=2;{data}\x1b\\\
                     \x1b[38;2;0;0;7m{}{}\x1b[39m|\r\n\x1b[38;2;0;0;7m{}\u{10EEEE}\x1b[39m",
                    cell(r0, c0),
                    cell(r0, c1),
                    cell(r1, c0),
                )
                .as_bytes(),
            )
            .unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        // The second row's second cell has no diacritics: it continues the
        // cell before it.
        assert_eq!(placed(&snapshot), [(0, 0, 2, 1), (0, 1, 2, 1)]);
        assert_eq!(snapshot.images[1].source, [0.0, 16.0, 16.0, 16.0]);
        assert!(snapshot.images.iter().all(|tile| tile.below_text));
        // The cells read blank; the bar after them is text.
        assert_eq!(snapshot.text_grid(), "  |\n\n\n");
        // Without its virtual placement, or with another id, nothing shows.
        let mut other = Terminal::new(2, 4);
        other
            .process(format!("\x1b[38;2;0;0;8m{}", cell(r0, c0)).as_bytes())
            .unwrap();
        assert!(other.snapshot(&Theme::default()).images.is_empty());
    }

    #[test]
    fn sixel_shows_until_text_covers_it_and_a_clear_removes_it() {
        let mut terminal = Terminal::new(4, 6);
        // 8x32 red pixels: one cell across, two down; the cursor goes on
        // to the line after it.
        terminal
            .process(b"\x1b[1;2H\x1bP0;1;0q\"1;1;8;32#1;2;100;0;0#1!8~-!8~-!8~-!8~-!8~-!8~\x1b\\")
            .unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        assert_eq!(placed(&snapshot), [(1, 0, 1, 1), (1, 1, 1, 1)]);
        assert_eq!(cursor_at(&terminal), (2, 1));
        // Text written over its second cell hides it there.
        terminal.process(b"\x1b[2;2HX").unwrap();
        assert_eq!(
            placed(&terminal.snapshot(&Theme::default())),
            [(1, 0, 1, 1)]
        );
        terminal.process(b"\x1b[2J").unwrap();
        assert!(terminal.snapshot(&Theme::default()).images.is_empty());
        // Other DCS strings still reach vt100 (which passes over them).
        terminal.process(b"\x1bP$qm\x1b\\ok").unwrap();
        assert!(terminal.contents().contains("ok"));
    }

    #[test]
    fn counts_past_the_screen_do_what_the_screens_size_does() {
        let text = "abcdefgh\r\n漢字漢字\r\n12345678\x1b[2;4H";
        for (last, size) in [('@', 8), ('L', 4), ('T', 4)] {
            let run = |count: &str| {
                let mut terminal = Terminal::with_scrollback(4, 8, 10);
                terminal.process(text.as_bytes()).unwrap();
                // Split before the last byte: vt100 has had the count.
                terminal
                    .process(format!("\x1b[{count}").as_bytes())
                    .unwrap();
                terminal.process(format!("{last}Z").as_bytes()).unwrap();
                terminal
            };
            let wanted = run(&size.to_string());
            for count in ["65535", "9999999999999", "9;9"] {
                let got = run(count);
                assert_eq!(got.contents(), wanted.contents(), "{count}{last}");
                assert_eq!(cursor_at(&got), cursor_at(&wanted), "{count}{last}");
            }
        }
        // Counts that fit, and other sequences with those last bytes, go on
        // as they came.
        let mut terminal = Terminal::new(2, 8);
        terminal
            .process(b"abcdef\x1b[1G\x1b[2@\x1b[99 @\x1b[?99T")
            .unwrap();
        assert_eq!(terminal.contents(), "  abcdef");
        // However many digits a count is written with.
        let mut terminal = Terminal::new(2, 8);
        let long = format!("abcdef\x1b[1G\x1b[{}2@", "0".repeat(40));
        terminal.process(long.as_bytes()).unwrap();
        assert_eq!(terminal.contents(), "  abcdef");
    }

    #[test]
    fn large_counts_cost_no_more_than_the_screen() {
        // Each took vt100 0.16 a second or more: an hour in all.
        let mut terminal = Terminal::new(24, 80);
        terminal
            .process(&b"\x1b[65535@\x1b[65535L\x1b[65535T".repeat(1000))
            .unwrap();
        // However the count is written: a control inside it, and more
        // digits than are kept.
        let long = format!("\x1b[{}65535@", "0".repeat(100));
        terminal.process(long.repeat(300).as_bytes()).unwrap();
        terminal.process(&b"\x1b[6\r5535@".repeat(300)).unwrap();
        terminal.process(b"\x1b[Hok").unwrap();
        assert_eq!(terminal.contents().trim_end(), "ok");
    }

    #[test]
    fn an_image_larger_than_the_screen_keeps_only_its_cells() {
        // The largest size an iTerm2 image can be given, placed away from
        // the corner, twice: only the cells on the screen are kept.
        let mut terminal = Terminal::new(3, 8);
        let data = png64(4, 2, [0, 0, 255, 255]);
        let image = format!(
            "\x1b[2;3H\x1b]1337;File=inline=1;width=65535;height=65535;\
             preserveAspectRatio=0:{data}\x07"
        );
        terminal.process(image.repeat(2).as_bytes()).unwrap();
        assert_eq!(
            placed(&terminal.snapshot(&Theme::default())),
            [(2, 1, 6, 1), (2, 2, 6, 1)]
        );
        // Text over it still hides it there, and a small one inside it
        // leaves it.
        terminal.process(b"\x1b[2;3HX\x1b[3;3H").unwrap();
        terminal
            .process(format!("\x1b]1337;File=inline=1;width=1;height=1:{data}\x07").as_bytes())
            .unwrap();
        assert_eq!(
            placed(&terminal.snapshot(&Theme::default())),
            [(3, 1, 5, 1), (2, 2, 6, 1), (2, 2, 1, 1)]
        );
    }

    #[test]
    fn iterm_inline_images_take_their_cells() {
        let mut terminal = Terminal::new(3, 8);
        let data = png64(4, 2, [0, 0, 255, 255]);
        terminal
            .process(
                format!(
                    "\x1b]1337;File=inline=1;size=9;width=4;height=1;preserveAspectRatio=0:{data}\x07"
                )
                .as_bytes(),
            )
            .unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        assert_eq!(placed(&snapshot), [(0, 0, 4, 1)]);
        assert_eq!(snapshot.images[0].source, [0.0, 0.0, 4.0, 2.0]);
        assert_eq!(cursor_at(&terminal), (0, 4));
        // Fitted, its aspect kept: 4x2 pixels in 4 cells of 8x16 fill the
        // width, and the part below the image is transparent.
        let mut fitted = Terminal::new(3, 8);
        fitted
            .process(format!("\x1b]1337;File=inline=1;width=4;height=1:{data}\x07").as_bytes())
            .unwrap();
        assert_eq!(
            fitted.snapshot(&Theme::default()).images[0].source,
            [0.0, 0.0, 4.0, 2.0]
        );
        // Not inline, or not an image: nothing, and the OSC title still
        // reaches vt100.
        let mut other = Terminal::new(2, 8);
        other
            .process(format!("\x1b]1337;File=inline=0:{data}\x07\x1b]0;title\x07ok").as_bytes())
            .unwrap();
        assert!(other.snapshot(&Theme::default()).images.is_empty());
        assert_eq!(other.contents(), "ok");
    }

    #[test]
    fn kitty_keyboard_flags_are_followed_for_each_screen() {
        let mut terminal = Terminal::new(2, 10);
        // Off: the query goes unanswered and no flags are reported.
        terminal.process(b"\x1b[>3u\x1b[?u").unwrap();
        assert!(terminal.take_replies().is_empty());
        assert_eq!(terminal.keyboard_flags().bits(), 0);
        let mut terminal = Terminal::new(2, 10);
        terminal.set_kitty_keyboard(true);
        terminal.process(b"\x1b[?u").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[?0u");
        // A session pushes on the alternate screen and pops before leaving.
        terminal.process(b"\x1b[?1049h\x1b[>3u\x1b[?u").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 3);
        assert_eq!(terminal.take_replies(), b"\x1b[?3u");
        terminal.process(b"\x1b[=8;2u").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 11);
        terminal.process(b"\x1b[=1;3u").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 10);
        // The main screen has its own stack.
        terminal.process(b"\x1b[?1049l").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 0);
        terminal.process(b"\x1b[?1049h").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 10);
        terminal.process(b"\x1b[<u").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 0);
        // Popping more than was pushed leaves none.
        terminal.process(b"\x1b[>1u\x1b[>2u\x1b[<5u").unwrap();
        assert_eq!(terminal.keyboard_flags().bits(), 0);
    }

    #[test]
    fn synchronized_updates_are_followed() {
        let mut terminal = Terminal::new(2, 10);
        terminal.process(b"\x1b[?2026ha").unwrap();
        assert!(terminal.in_synchronized_update());
        terminal.process(b"b\x1b[?2026l").unwrap();
        assert!(!terminal.in_synchronized_update());
        // Split across reads.
        terminal.process(b"\x1b[?20").unwrap();
        terminal.process(b"26h").unwrap();
        assert!(terminal.in_synchronized_update());
    }

    #[test]
    fn markers_and_filler_have_the_widths_they_need() {
        for index in [0, MARKERS - 1] {
            let c = char::from_u32(MARKER_FIRST + index as u32).unwrap();
            assert_eq!(c.width(), Some(0));
        }
        assert_eq!(FILLER.width(), Some(1));
    }

    #[test]
    fn a_zwj_sequence_takes_one_wide_cell() {
        let (terminal, snapshot) = screen("a👩\u{200d}👧b", 10);
        let row = &snapshot.rows[0];
        assert_eq!(row[1].text, "👩\u{200d}👧");
        assert_eq!(row[1].width, 2);
        assert!(row[2].is_continuation());
        assert_eq!(row[3].text, "b");
        assert_eq!(terminal.contents(), "a👩\u{200d}👧b");
    }

    #[test]
    fn every_cluster_takes_the_cells_rich_gives_it() {
        let clusters = [
            "👩\u{200d}👧",
            "👨\u{200d}👩\u{200d}👧\u{200d}👦",
            "👩🏽\u{200d}❤\u{fe0f}\u{200d}💋\u{200d}👨🏿",
            "👍🏽",
            "❤\u{fe0f}",
            "1\u{fe0f}\u{20e3}",
            "🇺🇸",
            "🏳\u{fe0f}\u{200d}🌈",
            "🏳\u{fe0f}\u{200d}⚧\u{fe0f}",
            "e\u{301}",
        ];
        for cluster in clusters {
            let (terminal, snapshot) = screen(&format!("{cluster}|"), 20);
            let width = rich::cells::cell_len(cluster);
            assert_eq!(
                cells(&snapshot)[..2],
                [(cluster, width as u8), ("|", 1)],
                "{cluster:?}"
            );
            assert_eq!(snapshot.rows[0][width].text, "|", "{cluster:?}");
            assert_eq!(terminal.contents(), format!("{cluster}|"));
        }
    }

    #[test]
    fn flags_pair_up() {
        let (_, snapshot) = screen("🇺🇸🇬🇧🇫", 20);
        assert_eq!(cells(&snapshot)[..3], [("🇺🇸", 2), ("🇬🇧", 2), ("🇫", 1)]);
    }

    #[test]
    fn text_zwj_and_escapes_pass_through() {
        // A sequence split by a cursor move does not join, and an OSC title
        // is left alone.
        let (_, snapshot) = screen("b👩\x1b[C\u{200d}👧\x1b]0;t👩\u{200d}👧\x07", 10);
        let row = &snapshot.rows[0];
        assert_eq!(row[0].text, "b");
        assert_eq!(row[1].text, "👩");
        assert_eq!(row[4].text, "👧");
        assert_eq!(row[4].width, 2);
    }

    #[test]
    fn clusters_are_interned_and_never_reused() {
        let mut terminal = Terminal::new(3, 20);
        terminal
            .process("👩\u{200d}👧\r\n👩\u{200d}👧".as_bytes())
            .unwrap();
        assert_eq!(terminal.clusters.len(), 1);
        // With every marker taken, a new cluster is printed as vt100 would,
        // and the cells already on screen keep their text.
        terminal.capacity = 1;
        terminal.process("\r\n👍🏽".as_bytes()).unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        assert_eq!(snapshot.rows[0][0].text, "👩\u{200d}👧");
        assert_eq!(snapshot.rows[2][0].text, "👍");
        assert_eq!(snapshot.rows[2][2].text, "🏽");
    }

    #[test]
    fn a_cluster_that_would_pass_the_margin_is_left_alone() {
        let (_, snapshot) = screen("abc❤\u{fe0f}", 4);
        assert_eq!(snapshot.rows[0][3].text, "❤\u{fe0f}");
        assert_eq!(snapshot.rows[0][3].width, 1);
    }

    #[test]
    fn characters_split_across_reads() {
        let bytes = "x👩\u{200d}👧❤\u{fe0f}y".as_bytes();
        let mut terminal = Terminal::new(1, 10);
        for byte in bytes {
            terminal.process(std::slice::from_ref(byte)).unwrap();
        }
        assert_eq!(terminal.contents(), "x👩\u{200d}👧❤\u{fe0f}y");
        assert_eq!(terminal.snapshot(&Theme::default()).rows[0][5].text, "y");
    }

    #[test]
    fn escapes_with_intermediate_bytes_print_nothing() {
        // `ESC ( B` selects a character set: the B is not printed, so a skin
        // tone or ZWJ after it does not join the cell before.
        for text in [
            "ab\x1b(B\u{1F3FD}",
            "ab\x1b(B\u{200d}\u{1F467}",
            "ab\x1b#8\x1b( B",
        ] {
            let mut terminal = Terminal::new(1, 10);
            terminal.process(text.as_bytes()).unwrap();
            let mut parser = vt100::Parser::new(1, 10, 0);
            parser.process(text.as_bytes());
            assert_eq!(terminal.contents(), parser.screen().contents(), "{text:?}");
        }
        let (_, snapshot) = screen("ab\x1b(B\u{1F3FD}", 10);
        assert_eq!(snapshot.rows[0][1].text, "b");
        assert_eq!(snapshot.rows[0][2].text, "\u{1F3FD}");
    }

    #[test]
    fn a_flood_of_combining_marks_takes_linear_time() {
        // Each mark re-measured the whole cluster: 40,000 took ten seconds.
        let mut text = String::from("a");
        text.extend(std::iter::repeat_n('\u{301}', 40_000));
        text.push('b');
        let start = std::time::Instant::now();
        let mut terminal = Terminal::new(2, 10);
        terminal.process(text.as_bytes()).unwrap();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
        assert!(terminal.contents().starts_with("a\u{301}"));
        assert!(terminal.contents().ends_with('b'));
    }

    #[test]
    fn cells_read_back_as_rich_prints_them() {
        let mut terminal = Terminal::with_scrollback(2, 10, 10);
        terminal
            .process("a👩\u{200d}👧b\r\nl2\r\nl3".as_bytes())
            .unwrap();
        // The first line scrolled off the top; the scrollback shows it.
        terminal.set_scrollback(1);
        assert_eq!(terminal.screen().scrollback(), 1);
        let row = terminal.screen().row(0);
        let text: Vec<(&str, u8)> = row.iter().map(|c| (c.text(), c.width())).collect();
        assert_eq!(
            text[..4],
            [("a", 1), ("👩\u{200d}👧", 2), ("", 0), ("b", 1)]
        );
        assert_eq!(terminal.screen().cell(0, 1), Some(row[1]));
        assert_eq!(terminal.screen().cell(0, 10), None);
        terminal.set_scrollback(0);
        assert_eq!(terminal.contents(), "l2\nl3");
    }

    #[test]
    fn the_view_reports_modes_and_colours() {
        let mut terminal = Terminal::new(2, 10);
        let screen = terminal.screen();
        assert_eq!(
            (screen.mouse_mode(), screen.mouse_encoding()),
            (MouseMode::None, MouseEncoding::Default)
        );
        assert!(!screen.bracketed_paste() && !screen.application_cursor());
        terminal
            .process(
                b"\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1h\x1b[?25l\x1b[2;7;38;5;3;48;2;1;2;3mx",
            )
            .unwrap();
        let screen = terminal.screen();
        assert_eq!(
            (screen.mouse_mode(), screen.mouse_encoding()),
            (MouseMode::ButtonMotion, MouseEncoding::Sgr)
        );
        assert!(screen.bracketed_paste() && screen.application_cursor());
        assert!(!screen.cursor().visible);
        let cell = screen.row(0)[0];
        assert!(cell.dim() && cell.inverse() && !cell.bold());
        assert_eq!(
            (cell.fg(), cell.bg()),
            (ScreenColor::Indexed(3), ScreenColor::Rgb(1, 2, 3))
        );
    }

    #[test]
    fn images_can_be_turned_off() {
        let data = png64(16, 32, [255, 0, 0, 255]);
        let kitty = format!("x\x1b_Ga=T,f=100,i=5,c=2,r=2,q=2;{data}\x1b\\y");
        let iterm = format!("\x1b]1337;File=inline=1;width=2;height=1:{data}\x07z\x1b]0;t\x07");
        let sixel = "\x1bP0;1;0q\"1;1;8;32#1;2;100;0;0#1!8~-!8~\x1b\\w";
        let mut terminal = Terminal::new(4, 10);
        terminal.set_images(false);
        terminal
            .process(format!("{kitty}{iterm}{sixel}").as_bytes())
            .unwrap();
        let snapshot = terminal.snapshot(&Theme::default());
        assert!(snapshot.images.is_empty());
        // Nothing moved the cursor: the text runs on.
        assert_eq!(terminal.contents(), "xyzw");
        assert!(terminal.string.is_empty());
    }

    #[test]
    fn a_vt100_panic_is_an_error() {
        // vt100 0.16 panics on a resize that cuts a wide character at the
        // right edge.
        let mut terminal = Terminal::new(2, 4);
        terminal.process("漢漢".as_bytes()).unwrap();
        let error = terminal
            .set_size(2, 3)
            .and_then(|()| terminal.process(b"x"))
            .unwrap_err();
        assert!(error.to_string().contains("emulator failed"), "{error}");
        assert!(terminal.error().is_some());
        assert!(terminal.process(b"x").is_err());
    }

    #[test]
    fn a_character_wider_than_the_screen_is_a_question_mark() {
        // Found by the nightly `vt` fuzz target (2026-12-26): U+17D8 is
        // three cells, which vt100 0.16 takes to be impossible.
        for (columns, text) in [
            (2, "\u{17d8}"),
            (1, "漢"),
            (1, "\u{17d8}"),
            (1, "👩\u{200d}👧"),
        ] {
            let mut terminal = Terminal::with_scrollback(3, columns, 10);
            terminal.process(text.as_bytes()).unwrap();
            let first = terminal.screen().row(0)[0].text();
            assert!(first.starts_with('?'), "{text:?}: {first:?}");
            terminal.process(b"\r\nok").unwrap();
            assert!(terminal.contents().contains('k'), "{text:?}");
            let _ = terminal.snapshot(&Theme::default());
        }
        // Where it fits, it is printed as it came.
        for (columns, text) in [(3, "\u{17d8}"), (80, "\u{17d8}"), (2, "漢")] {
            let mut terminal = Terminal::new(2, columns);
            terminal.process(text.as_bytes()).unwrap();
            assert_eq!(terminal.contents(), text);
        }
    }

    #[test]
    fn a_byte_after_an_invalid_one_is_read() {
        // The same fuzz input: the bytes after a stray one went to vt100
        // unread, so a character among them was not measured.
        let mut terminal = Terminal::new(2, 2);
        terminal.process(b"\xf0\xe1\x9f\x98").unwrap();
        assert_eq!(terminal.contents(), "?");
        // A cluster after a stray byte is one cluster.
        let mut terminal = Terminal::new(1, 10);
        terminal
            .process("\u{1F469}\u{200d}\u{1F467}b".as_bytes())
            .unwrap();
        let plain = terminal.contents();
        let mut terminal = Terminal::new(1, 10);
        let mut bytes = vec![0xf0];
        bytes.extend("\u{1F469}\u{200d}\u{1F467}b".as_bytes());
        terminal.process(&bytes).unwrap();
        assert_eq!(terminal.contents(), plain);
        assert_eq!(terminal.screen().row(0)[2].text(), "b");
        // An escape is one, so a query after a stray byte is answered.
        let mut terminal = Terminal::new(2, 10);
        terminal.process(b"ab\xe1\x1b[6n").unwrap();
        assert_eq!(terminal.take_replies(), b"\x1b[1;3R");
        // Invalid bytes show nothing, wherever they are split.
        let mut terminal = Terminal::new(2, 10);
        for byte in b"a\xf0\x9fb\xffc\xe1\x9f" {
            terminal.process(&[*byte]).unwrap();
        }
        terminal.process(b"d").unwrap();
        assert_eq!(terminal.contents(), "abcd");
    }
}
