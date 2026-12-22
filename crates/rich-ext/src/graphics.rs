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
//!
//! On Windows the same questions go through the console ([`ask_terminal`]):
//! with virtual-terminal input on for the exchange, the console host, or
//! the terminal behind it through ConPTY (Windows Terminal, VS Code's
//! terminal), answers as a Unix terminal does. A terminal's answer beats
//! what its environment variables suggest: an inherited `WT_SESSION` says
//! nothing about the terminal a program is in now.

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
/// exchange and restored after. `None` without a controlling terminal (on
/// Windows, a console), when the process is not in the terminal's
/// foreground process group, when input is already waiting to be read, or
/// when the terminal does not answer in time.
///
/// Only call it when the program is interactive: it writes to and reads
/// from `/dev/tty` (on Windows, the console, through [`ask_terminal`]).
pub fn query_cell_pixels(timeout: Duration) -> Option<CellPixels> {
    #[cfg(unix)]
    {
        query_unix(timeout)
    }
    #[cfg(not(unix))]
    {
        ask_terminal(b"\x1b[16t\x1b[c", timeout, |bytes| {
            attributes_reply(bytes).is_some()
        })
        .and_then(|bytes| parse_cell_pixels_reply(&bytes))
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
/// ends the wait at once. Through [`ask_terminal`], so with the same care
/// as [`query_cell_pixels`]: never when input is waiting, the terminal in
/// raw mode for the exchange and restored after; on Unix only from the
/// foreground. `None` where it cannot ask (no terminal or console, a
/// background job, typeahead).
///
/// Call it before the program takes the terminal over, and only when it
/// is interactive.
pub fn query_graphics(timeout: Duration) -> Option<GraphicsReply> {
    ask_terminal(GRAPHICS_QUERY, timeout, |bytes| {
        attributes_reply(bytes).is_some() || bytes.len() > 4096
    })
    .map(|bytes| parse_graphics_replies(&bytes))
}

/// Ask the controlling terminal `query` and read its replies until `done`
/// says they are complete or `timeout` passes: everything read, reply or
/// not. End `query` with a device-attributes request (`CSI c`), which every
/// terminal answers, and let `done` look for its reply, so a terminal that
/// knows none of the rest ends the wait at once.
///
/// On Unix through `/dev/tty`, in raw mode, only from the terminal's
/// foreground process group. On Windows through the console (`CONIN$` and
/// `CONOUT$`), with virtual-terminal input on and line input and echo off
/// for the exchange: the console host (or the terminal behind it, through
/// ConPTY) answers there as it would a Unix program. Either way the modes
/// are put back after, and nothing is asked when input is already waiting
/// (typeahead belongs to whatever reads next). `None` where it cannot ask.
pub fn ask_terminal(
    query: &[u8],
    timeout: Duration,
    done: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    #[cfg(unix)]
    {
        with_raw_tty(|tty| {
            rustix::io::write(tty, query).ok()?;
            Some(read_replies(
                timeout,
                |left| {
                    if readable(tty, left) != Some(true) {
                        return None;
                    }
                    let mut chunk = [0u8; 256];
                    match rustix::io::read(tty, &mut chunk) {
                        Ok(n) if n > 0 => Some(chunk[..n].to_vec()),
                        _ => None,
                    }
                },
                done,
            ))
        })
    }
    #[cfg(windows)]
    {
        console::ask(query, timeout, done)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (query, timeout, done);
        None
    }
}

/// Read through `read` until `done` says the bytes are complete or
/// `timeout` passes. `read` waits at most the time it is given for more
/// bytes: `Some` with what came (maybe nothing, for an input event that was
/// not a byte), `None` when nothing came in time or the source failed.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
fn read_replies(
    timeout: Duration,
    mut read: impl FnMut(Duration) -> Option<Vec<u8>>,
    done: impl Fn(&[u8]) -> bool,
) -> Vec<u8> {
    use std::time::Instant;
    let deadline = Instant::now() + timeout;
    let mut bytes: Vec<u8> = Vec::new();
    while !done(&bytes) {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        match read(left) {
            Some(chunk) => bytes.extend_from_slice(&chunk),
            None => break,
        }
    }
    bytes
}

/// The Windows console side of [`ask_terminal`].
#[cfg(windows)]
#[allow(unsafe_code)]
mod console {
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, WriteFile,
    };
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, ENABLE_PROCESSED_OUTPUT,
        ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
        GetNumberOfConsoleInputEvents, INPUT_RECORD, KEY_EVENT, PeekConsoleInputW,
        ReadConsoleInputW, SetConsoleMode,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    /// A console handle, closed when dropped.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by `open` and is closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// The console's input (`CONIN$`) or screen (`CONOUT$`), whatever
    /// standard input and output are.
    fn open(name: &str) -> Option<Handle> {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives
        // the call; no security attributes or template are passed.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(Handle(handle))
    }

    fn mode(handle: &Handle) -> Option<u32> {
        let mut mode = 0;
        // SAFETY: `handle` is open and `mode` is a valid out pointer.
        (unsafe { GetConsoleMode(handle.0, &mut mode) } != 0).then_some(mode)
    }

    fn set_mode(handle: &Handle, mode: u32) -> bool {
        // SAFETY: `handle` is open.
        unsafe { SetConsoleMode(handle.0, mode) != 0 }
    }

    /// The input records waiting (up to 256), read (`take`) or only
    /// looked at.
    fn records(input: &Handle, take: bool) -> Option<Vec<INPUT_RECORD>> {
        let mut waiting = 0u32;
        // SAFETY: `input` is open and `waiting` a valid out pointer.
        if unsafe { GetNumberOfConsoleInputEvents(input.0, &mut waiting) } == 0 {
            return None;
        }
        if !take && waiting == 0 {
            return Some(Vec::new());
        }
        let count = waiting.clamp(1, 256);
        // SAFETY: INPUT_RECORD is plain data, valid all zeroes.
        let mut buffer = vec![unsafe { std::mem::zeroed::<INPUT_RECORD>() }; count as usize];
        let mut read = 0u32;
        // SAFETY: `buffer` holds `count` records, `read` is a valid out
        // pointer, and `input` is open.
        let ok = unsafe {
            if take {
                ReadConsoleInputW(input.0, buffer.as_mut_ptr(), count, &mut read)
            } else {
                PeekConsoleInputW(input.0, buffer.as_mut_ptr(), count, &mut read)
            }
        };
        if ok == 0 {
            return None;
        }
        buffer.truncate(read as usize);
        Some(buffer)
    }

    /// The characters of the key presses among `records`: with
    /// virtual-terminal input on, a terminal's reply arrives as these.
    fn typed(records: &[INPUT_RECORD]) -> Vec<u16> {
        records
            .iter()
            .filter(|record| u32::from(record.EventType) == KEY_EVENT)
            .filter_map(|record| {
                // SAFETY: the record is a key event, so `KeyEvent` is the
                // union's member in use.
                let key = unsafe { record.Event.KeyEvent };
                // SAFETY: `UnicodeChar` is the member ReadConsoleInputW fills.
                let unit = unsafe { key.uChar.UnicodeChar };
                (key.bKeyDown != 0 && unit != 0).then_some(unit)
            })
            .collect()
    }

    /// Whether a key is down among `records`, whatever it types: an
    /// arrow, function or navigation key has no character but is the
    /// user's all the same. A key's release (the Enter that started the
    /// program) is not a press.
    fn pressed(records: &[INPUT_RECORD]) -> bool {
        records.iter().any(|record| {
            u32::from(record.EventType) == KEY_EVENT
                // SAFETY: the record is a key event, so `KeyEvent` is the
                // union's member in use.
                && unsafe { record.Event.KeyEvent }.bKeyDown != 0
        })
    }

    /// Puts the console's modes back when dropped.
    struct Restore<'a> {
        input: (&'a Handle, u32),
        output: (&'a Handle, u32),
    }

    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            set_mode(self.input.0, self.input.1);
            set_mode(self.output.0, self.output.1);
        }
    }

    pub(super) fn ask(
        query: &[u8],
        timeout: Duration,
        done: impl Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let input = open("CONIN$")?;
        let output = open("CONOUT$")?;
        let (input_mode, output_mode) = (mode(&input)?, mode(&output)?);
        // A key already pressed is the user's: do not ask (its reply would
        // be read among their keys) and do not read it.
        if pressed(&records(&input, false)?) {
            return None;
        }
        let raw = (input_mode & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
            | ENABLE_VIRTUAL_TERMINAL_INPUT;
        let _restore = Restore {
            input: (&input, input_mode),
            output: (&output, output_mode),
        };
        if !set_mode(&input, raw)
            || !set_mode(
                &output,
                output_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            )
        {
            return None;
        }
        let mut written = 0u32;
        // SAFETY: `query` is valid for its length, `written` is a valid
        // out pointer, and the write is synchronous (no OVERLAPPED).
        let wrote = unsafe {
            WriteFile(
                output.0,
                query.as_ptr(),
                u32::try_from(query.len()).ok()?,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if wrote == 0 {
            return None;
        }
        Some(super::read_replies(
            timeout,
            |left| {
                let millis = u32::try_from(left.as_millis().max(1)).unwrap_or(u32::MAX - 1);
                // SAFETY: `input` is an open, waitable console handle.
                if unsafe { WaitForSingleObject(input.0, millis) } != WAIT_OBJECT_0 {
                    return None;
                }
                let units = typed(&records(&input, true)?);
                Some(String::from_utf16_lossy(&units).into_bytes())
            },
            done,
        ))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn key(down: bool, unit: u16, virtual_key: u16) -> INPUT_RECORD {
            // SAFETY: INPUT_RECORD is plain data, valid all zeroes.
            let mut record = unsafe { std::mem::zeroed::<INPUT_RECORD>() };
            record.EventType = KEY_EVENT as u16;
            record.Event.KeyEvent.bKeyDown = i32::from(down);
            record.Event.KeyEvent.wVirtualKeyCode = virtual_key;
            record.Event.KeyEvent.uChar.UnicodeChar = unit;
            record
        }

        #[test]
        fn a_key_with_no_character_is_a_press_and_a_release_is_not() {
            // An arrow key (VK_UP, 0x26) types nothing but is pressed.
            assert!(pressed(&[key(true, 0, 0x26)]));
            assert!(typed(&[key(true, 0, 0x26)]).is_empty());
            assert!(pressed(&[key(true, u16::from(b'a'), 0x41)]));
            // The release of the Enter that started the program.
            assert!(!pressed(&[key(false, 13, 0x0D)]));
            assert!(!pressed(&[]));
        }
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

    /// A terminal's replies as they come, in pieces: the reader stops at
    /// the device attributes, keeps what came before them (a Windows
    /// console gives input events with no character as empty pieces), and
    /// stops when the source has nothing more in time.
    #[test]
    fn reads_replies_from_a_stream_until_the_device_attributes() {
        let windows_terminal: [&[u8]; 6] = [
            b"",
            b"\x1bP>|Windows Terminal\x1b\\",
            b"\x1b[6;20;10t\x1b[?61;4;6;7;14",
            b"",
            b";21;22;23;24;28;32;42;52c",
            b"never read",
        ];
        let mut pieces = windows_terminal.iter();
        let bytes = read_replies(
            Duration::from_secs(5),
            |_| pieces.next().map(|piece| piece.to_vec()),
            |bytes| attributes_reply(bytes).is_some(),
        );
        assert_eq!(pieces.next(), Some(&&b"never read"[..]));
        let reply = parse_graphics_replies(&bytes);
        assert!(reply.answered && reply.sixel && !reply.kitty);
        assert_eq!(reply.cell_pixels, Some(CellPixels::new(10, 20)));
        assert_eq!(reply.graphics().unwrap().value, Graphics::Sixel);
        // VS Code's terminal (xterm.js) with its image addon on: Sixel in
        // the attributes, its name from XTVERSION.
        let vscode = parse_graphics_replies(b"\x1bP>|xterm.js(5.5.0)\x1b\\\x1b[?62;4;9;22c");
        assert_eq!(vscode.graphics().unwrap().value, Graphics::Sixel);
        // ... and with it off, or an older console host: no Sixel.
        let plain = parse_graphics_replies(b"\x1b[?1;0c");
        assert_eq!(plain.graphics().unwrap().value, Graphics::None);
        // A source that goes quiet ends the read with what came.
        let mut once = Some(b"\x1b[6;20;10t".to_vec());
        let bytes = read_replies(
            Duration::from_secs(5),
            |_| once.take(),
            |bytes| attributes_reply(bytes).is_some(),
        );
        assert_eq!(
            parse_cell_pixels_reply(&bytes),
            Some(CellPixels::new(10, 20))
        );
        // No time at all: nothing is read.
        let bytes = read_replies(Duration::ZERO, |_| Some(b"x".to_vec()), |_| false);
        assert!(bytes.len() <= 1);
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
