//! What a terminal can draw beyond text: the graphics protocol, and
//! the size of one cell in pixels.
//!
//! [`TargetCapabilities`](crate::environment::TargetCapabilities) is
//! rs-rich-plugin-api's (core has none since 0.1.0), and since its 0.1.0 it
//! carries the graphics protocols (`sixel`, `kitty`, `iterm`) and the cell
//! size ([`CellPixels`]) that [`Report::to_target_capabilities`] fills. A
//! [`GraphicsEnvironment`] keeps the same facts with their provenance, for
//! a program choosing a protocol itself (`rich doctor`, micro assets). The
//! cell size comes from the terminal's
//! window size in pixels (`TIOCGWINSZ`'s pixel fields, divided by its rows
//! and columns); where the terminal leaves those at zero,
//! [`GraphicsEnvironment::system`] asks with a `CSI 16 t` query, and only
//! when both stdin and stdout are a terminal, so a pipe is never written a
//! query and never waits for a reply.
//!
//! The query shares the terminal with the user, so it stays out of the way:
//! it is skipped unless the process is in the terminal's foreground process
//! group (a background job that touched the terminal's modes would be
//! stopped with `SIGTTOU`), and skipped when input is already waiting
//! (typeahead belongs to whatever reads next). A device-attributes request
//! (`CSI c`) follows it, so the reader stops as soon as the terminal has
//! answered both. A byte read during the exchange that is not part of a
//! reply is dropped, never pushed back on the terminal's input queue:
//! `TIOCSTI` would replay whatever arrived (another program's terminal
//! reply included) to the shell as typed input. Only a key pressed in the
//! milliseconds the terminal takes to answer can be lost that way.

use std::time::Duration;

use crate::capabilities::{
    Capabilities, ColorDepth, Environment, Field, Graphics, Origin, Report, SystemEnvironment,
};
use crate::environment::CellPixels;

/// The cell size in a `CSI 16 t` reply (`ESC [ 6 ; height ; width t`), if
/// `bytes` holds one.
pub fn parse_cell_pixels_reply(bytes: &[u8]) -> Option<CellPixels> {
    let text = std::str::from_utf8(bytes).ok()?;
    let start = text.find("\x1b[6;")?;
    let body = &text[start + 4..];
    let end = body.find('t')?;
    let (height, width) = body[..end].split_once(';')?;
    CellPixels::parse(&format!("{width}x{height}"))
}

/// Ask the controlling terminal for its cell size with `CSI 16 t`, waiting
/// at most `timeout` for the reply. The terminal is put in raw mode for the
/// exchange and restored after. `None` without a controlling terminal, on
/// Windows, when the process is not in the terminal's foreground process
/// group, when input is already waiting to be read, or when the terminal
/// does not answer in time.
///
/// Only call it when the program is interactive: it writes to and reads
/// from `/dev/tty`.
pub fn query_cell_pixels(timeout: Duration) -> Option<CellPixels> {
    #[cfg(unix)]
    {
        query_unix(timeout)
    }
    #[cfg(not(unix))]
    {
        let _ = timeout;
        None
    }
}

#[cfg(unix)]
fn query_unix(timeout: Duration) -> Option<CellPixels> {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};

    let tty = open(
        "/dev/tty",
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    // A background job may not change the terminal's modes or read from it:
    // the kernel would stop it (SIGTTOU, SIGTTIN) until `fg`. Ask only from
    // the foreground, with both signals blocked so a job sent to the
    // background in between is not stopped (its read fails with EIO).
    if !in_foreground(&tty) {
        return None;
    }
    let _blocked = JobSignals::block()?;
    if !in_foreground(&tty) {
        return None;
    }
    let saved = tcgetattr(&tty).ok()?;
    let mut raw = saved.clone();
    raw.make_raw();
    tcsetattr(&tty, OptionalActions::Now, &raw).ok()?;
    // In raw mode a partly typed line is readable too: anything waiting is
    // the user's, for whatever reads next, so there is no query.
    let cell = if input_waiting(&tty) {
        None
    } else {
        exchange(&tty, timeout).0
    };
    let _ = tcsetattr(&tty, OptionalActions::Now, &saved);
    cell
}

/// Whether this process is in `tty`'s foreground process group.
#[cfg(unix)]
fn in_foreground(tty: &rustix::fd::OwnedFd) -> bool {
    rustix::termios::tcgetpgrp(tty).is_ok_and(|group| group == rustix::process::getpgrp())
}

/// Whether `tty` has input waiting, without waiting.
#[cfg(unix)]
fn input_waiting(tty: &rustix::fd::OwnedFd) -> bool {
    // An error counts as waiting: when in doubt, do not read.
    readable(tty, Duration::ZERO) != Some(false)
}

/// Whether `tty` has input to read within `timeout`; `None` on an error.
/// This is `select`, not `poll`: macOS's `poll` does not support terminal
/// devices (it answers `POLLNVAL` for `/dev/tty`).
#[cfg(unix)]
#[allow(unsafe_code)]
fn readable(tty: &rustix::fd::OwnedFd, timeout: Duration) -> Option<bool> {
    use rustix::fd::AsRawFd;
    let fd = tty.as_raw_fd();
    if !(0..libc::FD_SETSIZE as i32).contains(&fd) {
        return None;
    }
    let mut wait = libc::timeval {
        tv_sec: timeout.as_secs().try_into().unwrap_or(libc::time_t::MAX),
        tv_usec: timeout.subsec_micros() as _,
    };
    // SAFETY: `set` is initialised by FD_ZERO before use, `fd` is open and
    // below FD_SETSIZE, and select only reads and writes `set` and `wait`.
    let ready = unsafe {
        let mut set: libc::fd_set = std::mem::zeroed();
        libc::FD_ZERO(&mut set);
        libc::FD_SET(fd, &mut set);
        libc::select(
            fd + 1,
            &mut set,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut wait,
        )
    };
    match ready {
        0 => Some(false),
        n if n > 0 => Some(true),
        _ => None,
    }
}

/// `SIGTTOU` and `SIGTTIN` blocked on this thread until dropped.
#[cfg(unix)]
struct JobSignals(libc::sigset_t);

// rustix has no safe wrapper for the signal mask.
#[cfg(unix)]
#[allow(unsafe_code)]
impl JobSignals {
    fn block() -> Option<JobSignals> {
        // SAFETY: the sets are initialised by sigemptyset before use, and
        // pthread_sigmask only reads `set` and writes `old`.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTTOU);
            libc::sigaddset(&mut set, libc::SIGTTIN);
            let mut old: libc::sigset_t = std::mem::zeroed();
            (libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old) == 0).then_some(JobSignals(old))
        }
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
impl Drop for JobSignals {
    fn drop(&mut self) {
        // SAFETY: restores the mask `block` saved.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.0, std::ptr::null_mut());
        }
    }
}

/// What one escape sequence read during the exchange turned out to be.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
enum Reply {
    /// Not finished yet.
    Partial,
    /// The `CSI 16 t` reply, when it names a cell size.
    CellSize(Option<CellPixels>),
    /// The device-attributes reply (`ESC [ ? … c`): the terminal has
    /// answered everything asked.
    Attributes,
    /// Not a reply to either question: the user's input.
    Other,
}

/// Classify `sequence`, which starts with ESC.
#[cfg_attr(not(unix), allow(dead_code))]
fn classify(sequence: &[u8]) -> Reply {
    let Some(rest) = sequence.strip_prefix(b"\x1b") else {
        return Reply::Other;
    };
    let Some((&first, rest)) = rest.split_first() else {
        return Reply::Partial;
    };
    if first != b'[' {
        return Reply::Other;
    }
    let (attributes, body) = match rest.split_first() {
        None => return Reply::Partial,
        Some((b'?', body)) => (true, body),
        Some(_) => (false, rest),
    };
    let Some((&last, params)) = body.split_last() else {
        return Reply::Partial;
    };
    let in_params = |b: &u8| b.is_ascii_digit() || *b == b';';
    if !params.iter().all(in_params) || sequence.len() > 32 {
        return Reply::Other;
    }
    match (attributes, last) {
        (_, b) if in_params(&b) => Reply::Partial,
        (true, b'c') => Reply::Attributes,
        (false, b't') => Reply::CellSize(parse_cell_pixels_reply(sequence)),
        _ => Reply::Other,
    }
}

/// Write the query and a device-attributes request, and read the replies
/// a byte at a time until the second arrives or `timeout` passes. Returns
/// the cell size and the bytes read that were not part of a reply.
#[cfg(unix)]
fn exchange(tty: &rustix::fd::OwnedFd, timeout: Duration) -> (Option<CellPixels>, Vec<u8>) {
    use std::time::Instant;

    if rustix::io::write(tty, b"\x1b[16t\x1b[c").is_err() {
        return (None, Vec::new());
    }
    let deadline = Instant::now() + timeout;
    let mut cell = None;
    let mut sequence: Vec<u8> = Vec::new();
    let mut stray: Vec<u8> = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if readable(tty, left) != Some(true) {
            break;
        }
        let mut byte = [0u8; 1];
        if !matches!(rustix::io::read(tty, &mut byte), Ok(1)) {
            break;
        }
        if sequence.is_empty() && byte[0] != 0x1b {
            stray.push(byte[0]);
            continue;
        }
        sequence.push(byte[0]);
        match classify(&sequence) {
            Reply::Partial => {}
            Reply::CellSize(found) => {
                cell = cell.or(found);
                sequence.clear();
            }
            Reply::Attributes => {
                sequence.clear();
                break;
            }
            Reply::Other => stray.append(&mut sequence),
        }
    }
    stray.append(&mut sequence);
    (cell, stray)
}

/// What a terminal answered when asked about its graphics
/// ([`query_graphics`]): asked, not inferred from environment variables,
/// so it is right in a terminal the variables do not name, over SSH and
/// inside a multiplexer that passes (or does not pass) a protocol through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GraphicsReply {
    /// The Kitty graphics query (`a=q`) was answered with `OK`.
    pub kitty: bool,
    /// The device attributes list Sixel (attribute 4).
    pub sixel: bool,
    /// The terminal's name and version, as `XTVERSION` gave it
    /// (`kitty(0.36.1)`, `WezTerm 20240203`, `tmux 3.4`).
    pub terminal: Option<String>,
    /// The size of one cell in pixels (`CSI 16 t`).
    pub cell_pixels: Option<CellPixels>,
    /// The device-attributes reply came: the terminal answered, and what
    /// it did not answer it does not have.
    pub answered: bool,
}

impl GraphicsReply {
    /// The terminal's name from `XTVERSION`, lower case, without its
    /// version: `kitty`, `ghostty`, `wezterm`, `iterm2`, `tmux`.
    pub fn terminal_name(&self) -> Option<String> {
        let text = self.terminal.as_deref()?.trim();
        let end = text
            .find(|c: char| c == '(' || c == ' ' || c == '-' || c.is_ascii_digit())
            .unwrap_or(text.len());
        let name = text[..end].trim().to_ascii_lowercase();
        (!name.is_empty()).then_some(name)
    }

    /// Whether Kitty's Unicode placeholders can be relied on: the terminal
    /// answered the Kitty query and names itself as one that has them
    /// (kitty, Ghostty). The protocol has no query for placeholders
    /// themselves.
    pub fn unicode_placeholders(&self) -> bool {
        self.kitty && matches!(self.terminal_name().as_deref(), Some("kitty" | "ghostty"))
    }

    /// Whether the terminal names itself as one with iTerm2's inline
    /// images (iTerm2, WezTerm).
    pub fn iterm(&self) -> bool {
        matches!(
            self.terminal_name().as_deref(),
            Some("iterm" | "iterm2" | "wezterm")
        )
    }

    /// The best protocol the answers establish, and why, for people: Kitty
    /// where its placeholders are known, then iTerm2's inline images, then
    /// Sixel, else none. `None` when the terminal did not answer at all.
    pub fn graphics(&self) -> Option<Field<Graphics>> {
        if !self.answered {
            return None;
        }
        let name = self
            .terminal
            .clone()
            .unwrap_or_else(|| "the terminal".into());
        let field = |value, reason: String| Field::new(value, Origin::Observed, reason);
        Some(if self.unicode_placeholders() {
            field(
                Graphics::Kitty,
                format!("{name} answered the Kitty graphics query"),
            )
        } else if self.iterm() {
            field(Graphics::Iterm, format!("{name} has inline images"))
        } else if self.sixel {
            field(
                Graphics::Sixel,
                format!("{name}'s device attributes list Sixel"),
            )
        } else if self.kitty {
            field(
                Graphics::None,
                format!("{name}: Kitty graphics without Unicode placeholders, no Sixel"),
            )
        } else {
            field(Graphics::None, format!("{name}: no graphics protocol"))
        })
    }
}

/// The bytes [`query_graphics`] writes: a Kitty graphics query for a one
/// pixel image (`a=q`: nothing is stored or drawn), `XTVERSION`, the cell
/// size, then the device attributes, which every terminal answers and
/// which so end the wait.
pub const GRAPHICS_QUERY: &[u8] =
    b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[>q\x1b[16t\x1b[c";

/// Read a terminal's replies to [`GRAPHICS_QUERY`] out of `bytes`.
pub fn parse_graphics_replies(bytes: &[u8]) -> GraphicsReply {
    let text = String::from_utf8_lossy(bytes);
    let mut reply = GraphicsReply {
        cell_pixels: parse_cell_pixels_reply(bytes),
        ..GraphicsReply::default()
    };
    // Kitty: ESC _ G i=31 ; OK ESC \ (an error names an errno instead).
    if let Some(start) = text.find("\x1b_Gi=31") {
        let body = &text[start..];
        let end = body.find("\x1b\\").unwrap_or(body.len());
        reply.kitty = body[..end]
            .split_once(';')
            .is_some_and(|(_, answer)| answer.starts_with("OK"));
    }
    // XTVERSION: DCS > | name ST.
    if let Some(start) = text.find("\x1bP>|") {
        let body = &text[start + 4..];
        let end = body.find("\x1b\\").unwrap_or(body.len());
        let name: String = body[..end].chars().filter(|c| !c.is_control()).collect();
        if !name.trim().is_empty() {
            reply.terminal = Some(name.trim().to_owned());
        }
    }
    // Device attributes: ESC [ ? 62 ; 4 ; … c.
    if let Some((start, end)) = attributes_reply(bytes) {
        reply.answered = true;
        reply.sixel = text[start..end].split(';').any(|p| p == "4");
    }
    reply
}

/// Where the parameters of a complete device-attributes reply
/// (`ESC [ ? … c`) are in `bytes`.
fn attributes_reply(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(at) = bytes[from..].windows(3).position(|w| w == b"\x1b[?") {
        let start = from + at + 3;
        let len = bytes[start..]
            .iter()
            .take_while(|b| b.is_ascii_digit() || **b == b';')
            .count();
        if bytes.get(start + len) == Some(&b'c') {
            return Some((start, start + len));
        }
        from = start;
    }
    None
}

/// Ask the controlling terminal what graphics it has ([`GRAPHICS_QUERY`]),
/// waiting at most `timeout` for its answers; the device-attributes reply
/// ends the wait at once. The same care as [`query_cell_pixels`]: only
/// from the foreground, never when input is waiting, the terminal in raw
/// mode for the exchange and restored after. `None` where it cannot ask
/// (no controlling terminal, Windows, a background job, typeahead).
///
/// Call it before the program takes the terminal over, and only when it
/// is interactive.
pub fn query_graphics(timeout: Duration) -> Option<GraphicsReply> {
    #[cfg(unix)]
    {
        with_raw_tty(|tty| {
            use std::time::Instant;
            rustix::io::write(tty, GRAPHICS_QUERY).ok()?;
            let deadline = Instant::now() + timeout;
            let mut bytes: Vec<u8> = Vec::new();
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                if readable(tty, left) != Some(true) {
                    break;
                }
                let mut chunk = [0u8; 256];
                match rustix::io::read(tty, &mut chunk) {
                    Ok(n) if n > 0 => bytes.extend_from_slice(&chunk[..n]),
                    _ => break,
                }
                if attributes_reply(&bytes).is_some() || bytes.len() > 4096 {
                    break;
                }
            }
            Some(parse_graphics_replies(&bytes))
        })
    }
    #[cfg(not(unix))]
    {
        let _ = timeout;
        None
    }
}

/// Run `ask` with the controlling terminal in raw mode, from the
/// foreground and with no input waiting; restore it after.
#[cfg(unix)]
fn with_raw_tty<T>(ask: impl FnOnce(&rustix::fd::OwnedFd) -> Option<T>) -> Option<T> {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};

    let tty = open(
        "/dev/tty",
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    if !in_foreground(&tty) {
        return None;
    }
    let _blocked = JobSignals::block()?;
    if !in_foreground(&tty) {
        return None;
    }
    let saved = tcgetattr(&tty).ok()?;
    let mut raw = saved.clone();
    raw.make_raw();
    tcsetattr(&tty, OptionalActions::Now, &raw).ok()?;
    let answer = if input_waiting(&tty) { None } else { ask(&tty) };
    let _ = tcsetattr(&tty, OptionalActions::Now, &saved);
    answer
}

/// The window size stdout's terminal reports, as `(columns, rows)` and
/// `(x pixels, y pixels)`, when it is a terminal that says.
pub(crate) fn stdout_window() -> Option<((u16, u16), (u16, u16))> {
    #[cfg(unix)]
    {
        let size = rustix::termios::tcgetwinsize(std::io::stdout()).ok()?;
        Some(((size.ws_col, size.ws_row), (size.ws_xpixel, size.ws_ypixel)))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// What the terminal can draw beyond text, with where each answer came
/// from: the ext-side environment micro-asset renderers read (core's
/// `TargetCapabilities` is left as upstream has it).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct GraphicsEnvironment {
    /// The graphics protocol found (or overridden).
    pub graphics: Field<Graphics>,
    /// Whether Sixel was found, separately (WezTerm speaks both).
    pub sixel: Field<bool>,
    /// The size of one cell in pixels, when the terminal said.
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_cell_pixels"))]
    pub cell_pixels: Field<Option<CellPixels>>,
    /// stdout is a terminal.
    pub interactive: bool,
    /// Colour depth, for block renderings.
    pub color: ColorDepth,
    /// Whether emoji and block characters can be shown.
    pub unicode: bool,
    /// Whether animation may run (off with reduced motion or
    /// `RICH_ANIMATION=0`).
    pub animation: Field<bool>,
}

/// A cell size as `{"width": …, "height": …}`, the shape it has always
/// been serialized in (rs-rich-plugin-api's [`CellPixels`] has no serde).
#[cfg(feature = "serde")]
fn serialize_cell_pixels<S: serde::Serializer>(
    field: &Field<Option<CellPixels>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::Serialize;
    #[derive(Serialize)]
    struct Size {
        width: u32,
        height: u32,
    }
    Field::new(
        field.value.map(|cell| Size {
            width: cell.width(),
            height: cell.height(),
        }),
        field.origin.clone(),
        field.reason.clone(),
    )
    .serialize(serializer)
}

impl GraphicsEnvironment {
    /// From a capability report, reading the cell size from `env`: the
    /// `RICH_CELL_PIXELS=WxH` override, then the terminal's window size in
    /// pixels. Never queries the terminal.
    pub fn from_report(report: &Report, env: &dyn Environment) -> GraphicsEnvironment {
        let cell_pixels = crate::capabilities::cell_pixels_field(env, report.interactive.value);
        GraphicsEnvironment {
            graphics: report.graphics.clone(),
            sixel: report.sixel.clone(),
            cell_pixels,
            interactive: report.interactive.value,
            color: report.color.value,
            unicode: report.unicode.value,
            animation: report.animation.clone(),
        }
    }

    /// Detect from `env`, never querying the terminal.
    pub fn detect(env: &dyn Environment) -> GraphicsEnvironment {
        GraphicsEnvironment::from_report(&Capabilities::detect(env), env)
    }

    /// Detect from the process. When the cell size is still unknown and both
    /// stdin and stdout are a terminal, ask the terminal (`CSI 16 t`,
    /// waiting at most 500 ms) — from the foreground only, and only when no
    /// input is waiting ([`query_cell_pixels`]). Every terminal answers the
    /// device-attributes request sent with it, which ends the wait at once,
    /// so the timeout only bounds a terminal that answers nothing; a shorter
    /// one let a reply over a slow link arrive late, as typed input.
    pub fn system() -> GraphicsEnvironment {
        use std::io::IsTerminal;
        let mut environment = GraphicsEnvironment::detect(&SystemEnvironment);
        if environment.cell_pixels.value.is_none()
            && environment.interactive
            && std::io::stdin().is_terminal()
            && environment.graphics.value != Graphics::None
            && let Some(cell) = query_cell_pixels(Duration::from_millis(500))
        {
            environment.cell_pixels = Field::new(Some(cell), Origin::Inferred, "CSI 16 t reply");
        }
        environment
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::MapEnvironment;

    #[test]
    fn reads_what_a_kitty_terminal_answers() {
        let reply = parse_graphics_replies(
            b"\x1b_Gi=31;OK\x1b\\\x1bP>|kitty(0.36.1)\x1b\\\x1b[6;20;10t\x1b[?62;c",
        );
        assert!(reply.kitty && reply.answered && !reply.sixel);
        assert_eq!(reply.terminal_name().as_deref(), Some("kitty"));
        assert_eq!(reply.cell_pixels, Some(CellPixels::new(10, 20)));
        assert!(reply.unicode_placeholders());
        assert_eq!(reply.graphics().unwrap().value, Graphics::Kitty);
    }

    #[test]
    fn steps_down_by_what_was_answered_and_says_why() {
        // WezTerm: Kitty graphics, but no placeholders; inline images.
        let wezterm = parse_graphics_replies(
            b"\x1b_Gi=31;OK\x1b\\\x1bP>|WezTerm 20240203-110809-5046fc22\x1b\\\x1b[?65;4;6;18;22c",
        );
        assert!(wezterm.kitty && wezterm.sixel && !wezterm.unicode_placeholders());
        assert_eq!(wezterm.graphics().unwrap().value, Graphics::Iterm);
        // tmux built with Sixel: no Kitty answer.
        let tmux = parse_graphics_replies(b"\x1bP>|tmux 3.4\x1b\\\x1b[?1;2;4c");
        let field = tmux.graphics().unwrap();
        assert_eq!(field.value, Graphics::Sixel);
        assert!(field.reason.contains("tmux 3.4"), "{}", field.reason);
        // Kitty graphics, no placeholders, no Sixel: cells, and why.
        let konsole =
            parse_graphics_replies(b"\x1b_Gi=31;OK\x1b\\\x1bP>|Konsole 24.02\x1b\\\x1b[?62;1c");
        let field = konsole.graphics().unwrap();
        assert_eq!(field.value, Graphics::None);
        assert!(
            field.reason.contains("without Unicode placeholders"),
            "{}",
            field.reason
        );
        // A Kitty error is not support; a plain terminal has nothing.
        let plain = parse_graphics_replies(b"\x1b_Gi=31;ENOTSUP:no\x1b\\\x1b[?6c");
        assert!(!plain.kitty && plain.answered);
        assert_eq!(plain.graphics().unwrap().value, Graphics::None);
        // No device attributes: nothing is known.
        assert_eq!(parse_graphics_replies(b"abc").graphics(), None);
        // A `?` sequence that is not the attributes does not end the wait.
        assert_eq!(
            attributes_reply(b"\x1b[?2026;2$y\x1b[?62;4c"),
            Some((14, 18))
        );
    }

    #[test]
    fn parses_cell_sizes() {
        assert_eq!(CellPixels::parse("8x16"), Some(CellPixels::new(8, 16)));
        assert_eq!(
            CellPixels::parse(" 10 X 20 "),
            Some(CellPixels::new(10, 20))
        );
        assert_eq!(CellPixels::parse("0x16"), None);
        assert_eq!(CellPixels::parse("8"), None);
        assert_eq!(
            CellPixels::from_window((800, 600), (100, 30)),
            Some(CellPixels::new(8, 20))
        );
        assert_eq!(CellPixels::from_window((0, 0), (100, 30)), None);
    }

    #[test]
    fn parses_the_query_reply() {
        assert_eq!(
            parse_cell_pixels_reply(b"junk\x1b[6;18;9t"),
            Some(CellPixels::new(9, 18))
        );
        assert_eq!(parse_cell_pixels_reply(b"\x1b[6;18"), None);
        assert_eq!(parse_cell_pixels_reply(b"\x1b[4;600;800t"), None);
    }

    #[test]
    fn classifies_what_the_query_reads() {
        assert_eq!(classify(b"\x1b"), Reply::Partial);
        assert_eq!(classify(b"\x1b["), Reply::Partial);
        assert_eq!(classify(b"\x1b[6;18"), Reply::Partial);
        assert_eq!(classify(b"\x1b[?62;2"), Reply::Partial);
        assert_eq!(
            classify(b"\x1b[6;18;9t"),
            Reply::CellSize(Some(CellPixels::new(9, 18)))
        );
        assert_eq!(classify(b"\x1b[4;600;800t"), Reply::CellSize(None));
        assert_eq!(classify(b"\x1b[?62;22c"), Reply::Attributes);
        // Keys the user pressed: not replies, so dropped.
        assert_eq!(classify(b"\x1b[A"), Reply::Other);
        assert_eq!(classify(b"\x1bOP"), Reply::Other);
        assert_eq!(classify(b"\x1b\x1b"), Reply::Other);
        assert_eq!(classify(b"\x1b[1;5D"), Reply::Other);
    }

    #[test]
    fn cell_size_comes_from_the_window_on_a_terminal_only() {
        let tty = MapEnvironment::tty()
            .var("TERM", "xterm-kitty")
            .cell_pixels(9, 18);
        let environment = GraphicsEnvironment::detect(&tty);
        assert_eq!(environment.graphics.value, Graphics::Kitty);
        assert_eq!(environment.cell_pixels.value, Some(CellPixels::new(9, 18)));
        let pipe = MapEnvironment::new().cell_pixels(9, 18);
        assert_eq!(GraphicsEnvironment::detect(&pipe).cell_pixels.value, None);
        let forced = MapEnvironment::new().var("RICH_CELL_PIXELS", "10x20");
        let environment = GraphicsEnvironment::detect(&forced);
        assert_eq!(environment.cell_pixels.value, Some(CellPixels::new(10, 20)));
        assert_eq!(
            environment.cell_pixels.origin,
            Origin::Environment("RICH_CELL_PIXELS".into())
        );
    }
}
