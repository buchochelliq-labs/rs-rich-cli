//! A program's screen: a [`PtyHost`] followed by rs-rich-record's VT
//! emulator, read back as rich segments. Shared by the terminal pane and
//! [`ProgramEngine`](crate::ProgramEngine).

use std::collections::HashMap;

use rich::{Color, Segment, Style};
use rich_intuituive::interact::{Key, Mouse, MouseKind};
use rich_record::terminal::{MouseMode, ScreenCell, ScreenColor, Terminal};

use crate::host::{ExitStatus, Notify, PtyHost};
use crate::keys;

/// Rows of scrollback a pane keeps at most, whatever it is asked for.
pub(crate) const MAX_SCROLLBACK: usize = 100_000;

/// Styles kept made at once: past it they are made again as they are needed,
/// so a program that keeps changing colours costs no more.
const MAX_STYLES: usize = 4096;

/// The emulator a pane follows its program with: images off, since a pane
/// draws cells only (an image is read and dropped, never decoded).
fn emulator(rows: u16, columns: u16, scrollback: usize) -> Terminal {
    let mut terminal = Terminal::with_scrollback(rows, columns, scrollback);
    terminal.set_images(false);
    terminal
}

/// Whether `c` is left out of a cell's text: a control character, or a
/// format character that prints nothing but could make text read in
/// another order or pass for other text (the bidirectional controls, the
/// zero-width space, the word joiner and invisible operators, the
/// deprecated format characters, the byte order mark and the interlinear
/// annotation marks). The emulator puts such a character in the cell
/// before it; taken out, the cell keeps its columns. The joiners (U+200C,
/// U+200D), which emoji and several scripts need, stay.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c as u32,
            0x061c
                | 0x200b
                | 0x200e
                | 0x200f
                | 0x202a..=0x202e
                | 0x2060..=0x2064
                | 0x2066..=0x2069
                | 0x206a..=0x206f
                | 0xfeff
                | 0xfff9..=0xfffb
        )
}

/// A cell's text as the pane draws it: without [`hidden`] characters.
fn shown_text(text: &str) -> std::borrow::Cow<'_, str> {
    if text.chars().any(hidden) {
        std::borrow::Cow::Owned(text.chars().filter(|&c| !hidden(c)).collect())
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// A cell's foreground, background and attributes, as one key.
type StyleKey = (u32, u32, u8);

/// What changed when the host was read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pumped {
    /// New output reached the screen.
    pub output: bool,
    /// The program exited, now.
    pub exit: Option<ExitStatus>,
}

pub(crate) struct TermCore {
    pub host: Box<dyn PtyHost>,
    terminal: Terminal,
    scrollback: usize,
    /// The size the program was started at or last resized to.
    size: Option<(u16, u16)>,
    /// Rows scrolled back into the scrollback; 0 is the live screen.
    scroll: usize,
    pub exit: Option<ExitStatus>,
    /// Why the program could not start, or the emulator failed.
    pub error: Option<String>,
    styles: HashMap<StyleKey, Style>,
}

impl TermCore {
    pub fn new(host: Box<dyn PtyHost>, scrollback: usize) -> TermCore {
        let scrollback = scrollback.min(MAX_SCROLLBACK);
        TermCore {
            host,
            terminal: emulator(24, 80, scrollback),
            scrollback,
            size: None,
            scroll: 0,
            exit: None,
            error: None,
            styles: HashMap::new(),
        }
    }

    pub fn set_notify(&mut self, notify: Notify) {
        self.host.set_notify(notify);
    }

    /// Keep up to `rows` rows of scrollback: before the program starts.
    pub fn set_scrollback(&mut self, rows: usize) {
        if !self.started() {
            let rows = rows.min(MAX_SCROLLBACK);
            self.scrollback = rows;
            self.terminal = emulator(24, 80, rows);
        }
    }

    pub fn started(&self) -> bool {
        self.size.is_some()
    }

    /// Start the program at `columns` x `rows`, or tell it the pane's new
    /// size.
    pub fn fit(&mut self, columns: u16, rows: u16) {
        if columns == 0 || rows == 0 || self.size == Some((columns, rows)) {
            return;
        }
        if self.size.is_none() {
            self.resize_screen(columns, rows);
            self.size = Some((columns, rows));
            if let Err(error) = self.host.start(columns, rows) {
                self.error = Some(format!("could not start the program: {error}"));
            }
            return;
        }
        self.size = Some((columns, rows));
        self.resize_screen(columns, rows);
        if self.exit.is_none() {
            let _ = self.host.resize(columns, rows);
        }
    }

    fn resize_screen(&mut self, columns: u16, rows: u16) {
        if self.terminal.set_size(rows, columns).is_err() {
            // vt100 cannot cut some screens (a wide character at the new
            // edge): start again blank; the program redraws on the resize.
            self.terminal = emulator(rows, columns, self.scrollback);
        }
        self.set_scroll(self.scroll);
    }

    /// Read what the host has: output onto the screen, and the exit.
    pub fn pump(&mut self) -> Pumped {
        let mut pumped = Pumped::default();
        let bytes = self.host.read();
        if !bytes.is_empty() {
            pumped.output = true;
            if self.terminal.process(&bytes).is_err() {
                // What vt100 could not take is lost; the screen goes on.
                let (rows, columns) = self.terminal.screen().size();
                self.terminal = emulator(rows, columns, self.scrollback);
            }
            // Answers to the program's queries (the device attributes a
            // session waits for at its start) go back to it, as from a
            // terminal.
            let replies = self.terminal.take_replies();
            self.write(&replies);
            if self.scroll > 0 {
                // Keep the same lines in view while output pushes them up.
                self.set_scroll(self.scroll);
            }
        }
        if self.exit.is_none()
            && self.started()
            && let Some(status) = self.host.exit_status()
        {
            self.exit = Some(status.clone());
            pumped.exit = Some(status);
        }
        pumped
    }

    pub fn write(&mut self, bytes: &[u8]) {
        if self.exit.is_none() && self.started() && !bytes.is_empty() {
            let _ = self.host.write(bytes);
        }
    }

    /// Send a key, back at the live screen.
    pub fn key(&mut self, key: Key) {
        self.set_scroll(0);
        let application = self.terminal.screen().application_cursor();
        self.write(&keys::key_bytes(key, application));
    }

    pub fn paste(&mut self, text: &str) {
        self.set_scroll(0);
        let bracketed = self.terminal.screen().bracketed_paste();
        self.write(&keys::paste_bytes(text, bracketed));
    }

    /// Whether the program asked for the mouse.
    pub fn wants_mouse(&self) -> bool {
        self.terminal.screen().mouse_mode() != MouseMode::None
    }

    /// Give the program `mouse`; whether it was used. The wheel goes to
    /// the program when it asked for the mouse, as arrow keys on the
    /// alternate screen (as terminals do for pagers), and otherwise scrolls
    /// the scrollback.
    pub fn mouse(&mut self, mouse: Mouse) -> bool {
        let screen = self.terminal.screen();
        let alternate = screen.alternate_screen();
        if let Some(bytes) = keys::mouse_bytes(mouse, screen.mouse_mode(), screen.mouse_encoding())
        {
            self.set_scroll(0);
            self.write(&bytes);
            return true;
        }
        let wheel = match mouse.kind {
            MouseKind::ScrollUp => -1,
            MouseKind::ScrollDown => 1,
            _ => return false,
        };
        if alternate {
            let key = if wheel < 0 { "up" } else { "down" };
            let key = Key::parse(key).expect("a key name");
            for _ in 0..3 {
                self.key(key);
            }
        } else {
            self.scroll_by(-3 * wheel);
        }
        true
    }

    /// Scroll the view `rows` back (positive) or forward (negative).
    pub fn scroll_by(&mut self, rows: isize) {
        let target = (self.scroll as isize + rows).max(0) as usize;
        self.set_scroll(target);
    }

    fn set_scroll(&mut self, rows: usize) {
        self.terminal.set_scrollback(rows);
        self.scroll = self.terminal.screen().scrollback();
    }

    /// Rows scrolled back; 0 at the live screen.
    pub fn scrolled(&self) -> usize {
        self.scroll
    }

    /// The text cursor, when the program shows it and the live screen is
    /// in view.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        let cursor = self.terminal.screen().cursor();
        if self.scroll > 0 || !cursor.visible || self.exit.is_some() {
            return None;
        }
        Some((cursor.column, cursor.row))
    }

    /// The screen in view, as rich segments, one line per row.
    pub fn lines(&mut self) -> Vec<Vec<Segment>> {
        let screen = self.terminal.screen();
        let (rows, _) = screen.size();
        let mut runs: Vec<Vec<(String, StyleKey)>> = Vec::with_capacity(rows as usize);
        for y in 0..rows {
            let mut line = Vec::new();
            let mut run = String::new();
            let mut style_key: Option<StyleKey> = None;
            // Each cell, its cluster resolved: the cells a wide character or
            // a cluster covers after its first are continuations.
            for cell in screen.row(y) {
                if cell.is_continuation() {
                    continue;
                }
                let width = usize::from(cell.width());
                let text = shown_text(cell.text());
                let text = if !text.is_empty() && rich::cells::cell_len(&text) == width {
                    text
                } else {
                    // Keep the columns: what rich would measure otherwise
                    // is drawn as blanks.
                    std::borrow::Cow::Owned(" ".repeat(width))
                };
                let key = style_key_of(&cell);
                if let Some(previous) = style_key.filter(|k| *k != key) {
                    line.push((std::mem::take(&mut run), previous));
                }
                style_key = Some(key);
                run.push_str(&text);
            }
            if let Some(key) = style_key {
                line.push((run, key));
            }
            runs.push(line);
        }
        runs.into_iter()
            .map(|line| {
                line.into_iter()
                    .map(|(text, key)| Segment::new(text, Some(self.style(key))))
                    .collect()
            })
            .collect()
    }

    fn style(&mut self, key: StyleKey) -> Style {
        if self.styles.len() >= MAX_STYLES && !self.styles.contains_key(&key) {
            self.styles.clear();
        }
        self.styles
            .entry(key)
            .or_insert_with(|| make_style(key))
            .clone()
    }
}

impl Drop for TermCore {
    fn drop(&mut self) {
        if self.exit.is_none() {
            let _ = self.host.kill();
        }
    }
}

fn color_key(color: ScreenColor) -> u32 {
    match color {
        ScreenColor::Indexed(index) => 0x100 | index as u32,
        ScreenColor::Rgb(r, g, b) => 0x0100_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32,
        _ => 0,
    }
}

fn color_of(key: u32) -> Option<Color> {
    if key == 0 {
        None
    } else if key & 0x0100_0000 != 0 {
        Some(Color::from_rgb(
            (key >> 16) as u8,
            (key >> 8) as u8,
            key as u8,
        ))
    } else {
        Some(Color::from_ansi(key as u8))
    }
}

const BOLD: u8 = 1;
const DIM: u8 = 2;
const ITALIC: u8 = 4;
const UNDERLINE: u8 = 8;
const REVERSE: u8 = 16;

fn style_key_of(cell: &ScreenCell<'_>) -> StyleKey {
    let attrs = BOLD * cell.bold() as u8
        + DIM * cell.dim() as u8
        + ITALIC * cell.italic() as u8
        + UNDERLINE * cell.underline() as u8
        + REVERSE * cell.inverse() as u8;
    (color_key(cell.fg()), color_key(cell.bg()), attrs)
}

fn make_style((fg, bg, attrs): StyleKey) -> Style {
    let names: Vec<&str> = [
        (BOLD, "bold"),
        (DIM, "dim"),
        (ITALIC, "italic"),
        (UNDERLINE, "underline"),
        (REVERSE, "reverse"),
    ]
    .into_iter()
    .filter(|(bit, _)| attrs & bit != 0)
    .map(|(_, name)| name)
    .collect();
    let base = if names.is_empty() {
        Style::new()
    } else {
        Style::parse(&names.join(" ")).unwrap_or_default()
    };
    base.combine(&Style::from_color(color_of(fg), color_of(bg)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::ReplayHost;

    fn core(output: &str, columns: u16, rows: u16) -> TermCore {
        let mut core = TermCore::new(Box::new(ReplayHost::new().output(output)), 100);
        core.fit(columns, rows);
        core.pump();
        core
    }

    fn plain(lines: &[Vec<Segment>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.iter().map(|s| s.text.as_str()).collect::<String>())
            .collect()
    }

    #[test]
    fn styles_and_wide_text_keep_their_columns() {
        let mut core = core("\x1b[1;31mred\x1b[0m 漢字 👩\u{200d}👧|", 20, 2);
        let lines = core.lines();
        let text = plain(&lines);
        assert_eq!(text[0], "red 漢字 👩\u{200d}👧|        ");
        assert_eq!(rich::cells::cell_len(&text[0]), 20);
        let red = &lines[0][0];
        assert_eq!(red.text, "red");
        let style = red.style.as_ref().unwrap();
        assert_eq!(style.color(), Some(&Color::from_ansi(1)));
        assert_eq!(style.attr(0), Some(true));
    }

    #[test]
    fn styles_kept_are_bounded() {
        let host = ReplayHost::new();
        let handle = host.handle();
        let mut core = TermCore::new(Box::new(host), 0);
        core.fit(50, 10);
        // Every cell a colour of its own, 500 new ones a frame.
        for frame in 0..20u32 {
            let mut output = String::from("\x1b[H");
            for n in frame * 500..frame * 500 + 500 {
                output.push_str(&format!("\x1b[38;2;1;{};{}mx", n >> 8, n & 255));
            }
            handle.feed(&output);
            core.pump();
            let lines = core.lines();
            assert!(core.styles.len() <= 4096, "{} styles", core.styles.len());
            let n = frame * 500;
            assert_eq!(
                lines[0][0].style.as_ref().unwrap().color(),
                Some(&Color::from_rgb(1, (n >> 8) as u8, n as u8))
            );
        }
    }

    #[test]
    fn queries_are_answered() {
        // A session's start-up query: synchronized output, the kitty flags,
        // then the device attributes.
        let host = ReplayHost::new().output("\x1b[?2026$p\x1b[?u\x1b[c");
        let handle = host.handle();
        let mut core = TermCore::new(Box::new(host), 100);
        core.fit(10, 2);
        core.pump();
        assert_eq!(handle.take_written(), b"\x1b[?2026;2$y\x1b[?62c");
        handle.feed("\x1b[0c");
        core.pump();
        assert_eq!(handle.take_written(), b"\x1b[?62c");
    }

    #[test]
    fn format_characters_never_reach_the_screen() {
        // A right-to-left override, a zero-width space, a word joiner and
        // a byte order mark after letters; a joiner inside an emoji stays.
        let mut core = core(
            "ab\u{202e}cd\u{200b}e\u{2060}f\u{feff}|\u{2066}x\u{2069} 👩\u{200d}👧",
            20,
            1,
        );
        let line = plain(&core.lines()).remove(0);
        assert_eq!(line.trim_end(), "abcdef|x 👩\u{200d}👧");
        assert!(!line.chars().any(hidden), "{line:?}");
        assert_eq!(rich::cells::cell_len(&line), 20);
    }

    #[test]
    fn images_are_not_decoded_and_scrollback_is_capped() {
        // A Kitty image: read and dropped, the text after it in place.
        let mut core = core("\x1b_Ga=T,f=24,s=1,v=1;AAAA\x1b\\ok", 10, 1);
        assert_eq!(plain(&core.lines())[0].trim_end(), "ok");
        let core = TermCore::new(Box::new(ReplayHost::new()), usize::MAX);
        assert_eq!(core.scrollback, MAX_SCROLLBACK);
    }

    #[test]
    fn the_view_scrolls_back() {
        let mut core = core("1\r\n2\r\n3\r\n4", 5, 2);
        assert_eq!(plain(&core.lines())[0].trim_end(), "3");
        core.scroll_by(2);
        assert_eq!(core.scrolled(), 2);
        assert_eq!(plain(&core.lines())[0].trim_end(), "1");
        assert_eq!(core.cursor(), None);
        core.scroll_by(-10);
        assert_eq!(core.scrolled(), 0);
        assert_eq!(core.cursor(), Some((1, 1)));
    }
}
