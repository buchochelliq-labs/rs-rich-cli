//! [`BrowshEngine`]: pages as text from Browsh's HTTP server mode, for
//! read-only views.
//!
//! `browsh --http-server-mode` renders a page in its headless Firefox and
//! answers `GET /<url>` with the page as text (plain text with the
//! `X-Browsh-Raw-Mode: PLAIN` header). The engine asks over a plain socket
//! on its own thread, shows the text, and scrolls it with the keys and the
//! wheel; links and forms are not followed (that is Browsh's own terminal
//! mode, which [`ProgramEngine`](crate::ProgramEngine) runs).
//!
//! Browsh is a program the user installs; nothing is downloaded. The
//! engine starts it with a configuration of its own, in a temporary
//! directory removed when the engine goes, that binds its server to a free
//! port of `127.0.0.1` chosen for this engine (Browsh's own default is
//! port 4333 on every interface: anyone who could reach the machine could
//! have it fetch pages); the user's own Browsh configuration is not read.
//! To use that, start Browsh yourself and
//! [`connect`](BrowshEngine::connect).

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rich::Segment;
use rich_intuituive::interact::{KeyCode, MouseKind};

use crate::host::Notify;
use crate::web::{PageState, WebEngine, WebFrame, WebInput};

/// The largest answer read from Browsh: a larger page is an error.
pub(crate) const MAX_PAGE: usize = 16 * 1024 * 1024;
/// How long a page may take, including Browsh starting its browser.
const FETCH_TIMEOUT: Duration = Duration::from_secs(90);
/// The variable Browsh finds its configuration directory by, and where in
/// it its own directory is.
const CONFIG_HOME: (&str, &str) = if cfg!(windows) {
    ("APPDATA", "browsh")
} else if cfg!(target_os = "macos") {
    ("HOME", "Library/Application Support/browsh")
} else {
    ("XDG_CONFIG_HOME", "browsh")
};
/// The engine's configuration for Browsh: its HTTP server on `port` of
/// this computer only. Browsh reads its sample configuration first, so the
/// rest keeps Browsh's defaults.
fn config(port: u16) -> String {
    format!(
        "# Written by rs-rich-embed's BrowshEngine.\n\
         [http-server]\nport = {port}\nbind = \"127.0.0.1\"\n"
    )
}

/// A port of `127.0.0.1` free now, for Browsh's server.
fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// The Browsh an engine started: its process and its configuration, so
/// that [`end_all`](crate::end_all) can end it too.
#[derive(Default)]
struct Server {
    child: Option<Child>,
    config: Option<PathBuf>,
}

impl Server {
    /// End Browsh and its group, reap it, and remove its configuration.
    fn end(&mut self) {
        if let Some(mut child) = self.child.take() {
            kill_group(&child);
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(config) = self.config.take() {
            let _ = std::fs::remove_dir_all(config);
        }
    }
}

/// Every Browsh an engine started and has not ended.
static RUNNING: Mutex<Vec<Weak<Mutex<Server>>>> = Mutex::new(Vec::new());

/// End every Browsh an engine started: [`end_all`](crate::end_all)'s part.
pub(crate) fn end_all() {
    let all = std::mem::take(&mut *RUNNING.lock().unwrap_or_else(PoisonError::into_inner));
    for server in all.iter().filter_map(Weak::upgrade) {
        server.lock().unwrap_or_else(PoisonError::into_inner).end();
    }
}

#[derive(Default)]
struct Shared {
    /// The newest page's lines, until shown.
    page: Option<Result<Vec<String>, String>>,
    /// Which fetch is current: older ones' answers are dropped.
    generation: u64,
    notify: Option<Notify>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Pages as text from Browsh's HTTP server mode.
///
/// # Trust model
///
/// The engine starts Browsh with its HTTP server on a free port of
/// `127.0.0.1`, chosen for this engine. Browsh's server has no
/// authentication: while it runs, other programs and other users on this
/// machine can reach that port and have Browsh fetch pages as this user.
/// On Linux, before each page, the engine checks that the port is held by
/// this user, and asks nothing of a port another user holds. Use it on a
/// machine you do not share. An address goes to Browsh as it is: any
/// scheme Browsh's Firefox takes, `file:` included, so it is the app's to
/// trust ([`WebEngine::open`]).
///
/// # Lifecycle and limits
///
/// Browsh starts at the first page, in a process group of its own on Unix
/// with the Firefox it starts. Dropping the engine, or
/// [`end_all`](crate::end_all), ends the group (SIGKILL), reaps Browsh and
/// removes its configuration. A page's answer is read up to 16 MiB; a
/// larger one is an error.
///
/// `BrowshEngine` is `Send`, not `Sync`.
pub struct BrowshEngine {
    server: String,
    /// The program to start the server with; `None`: one is running.
    program: Option<String>,
    /// The Browsh this engine started, if it started one.
    running: Arc<Mutex<Server>>,
    /// The engine chose the port, and checks who listens on it.
    own_port: bool,
    shared: Arc<Mutex<Shared>>,
    lines: Vec<String>,
    scroll: usize,
    size: (u16, u16),
    history: Vec<String>,
    at: usize,
    loading: bool,
    error: Option<String>,
    /// The view needs a new frame.
    dirty: bool,
    /// Driven from one thread: `Send`, not `Sync`.
    _not_sync: std::marker::PhantomData<std::cell::Cell<()>>,
}

impl std::fmt::Debug for BrowshEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowshEngine")
            .field("server", &self.server)
            .field("program", &self.program)
            .field("size", &self.size)
            .field("history", &self.history)
            .field("at", &self.at)
            .field("loading", &self.loading)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl Default for BrowshEngine {
    fn default() -> Self {
        BrowshEngine::new()
    }
}

impl BrowshEngine {
    /// Start `browsh --http-server-mode` (from `PATH`) with the first
    /// page. It is started with the engine's own configuration, which binds
    /// it to a free port of `127.0.0.1` only, and ended, with the Firefox it
    /// started, when the engine goes.
    pub fn new() -> BrowshEngine {
        BrowshEngine {
            server: String::new(),
            program: Some("browsh".to_string()),
            running: Arc::default(),
            own_port: false,
            shared: Arc::default(),
            lines: Vec::new(),
            scroll: 0,
            size: (80, 24),
            history: Vec::new(),
            at: 0,
            loading: false,
            error: None,
            dirty: false,
            _not_sync: std::marker::PhantomData,
        }
    }

    /// Ask a Browsh server already running at `address` (`host:port`);
    /// none is started.
    pub fn connect(address: impl Into<String>) -> BrowshEngine {
        let mut engine = BrowshEngine::new();
        engine.server = address.into();
        engine.program = None;
        engine
    }

    /// Start the server with `program` instead of `browsh` from `PATH`.
    #[must_use]
    pub fn program(mut self, program: impl Into<String>) -> BrowshEngine {
        self.program = Some(program.into());
        self
    }

    fn start_server(&mut self) -> io::Result<()> {
        let Some(program) = &self.program else {
            return Ok(());
        };
        if lock_server(&self.running).child.is_some() {
            return Ok(());
        }
        // Its address is Browsh's own setting (`http-server` in its
        // config): the engine's own config says a free port of 127.0.0.1.
        // For another, start it yourself and `connect`.
        let port = free_port()?;
        let config = temporary_config(port)?;
        let mut command = Command::new(program);
        command
            .arg("--http-server-mode")
            .env(CONFIG_HOME.0, &config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A group of its own, with the Firefox it starts, to end together.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let child = command.spawn().map_err(|error| {
            let _ = std::fs::remove_dir_all(&config);
            io::Error::new(
                error.kind(),
                format!("could not start {program} (install Browsh, or connect to a running server): {error}"),
            )
        })?;
        {
            let mut running = lock_server(&self.running);
            running.child = Some(child);
            running.config = Some(config);
        }
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::downgrade(&self.running));
        self.server = format!("127.0.0.1:{port}");
        self.own_port = true;
        Ok(())
    }

    /// Fetch the history's current page on a thread of its own.
    fn fetch(&mut self) -> io::Result<()> {
        let Some(url) = self.history.get(self.at).cloned() else {
            return Ok(());
        };
        if let Err(error) = self.start_server() {
            self.error = Some(error.to_string());
            self.dirty = true;
            return Err(error);
        }
        self.loading = true;
        self.error = None;
        let generation = {
            let mut shared = lock(&self.shared);
            shared.generation += 1;
            shared.generation
        };
        let shared = Arc::clone(&self.shared);
        let server = self.server.clone();
        let own_port = self.own_port;
        thread::spawn(move || {
            let result = fetch_page(&server, &url, own_port);
            let notify = {
                let mut shared = lock(&shared);
                if shared.generation != generation {
                    return;
                }
                shared.page = Some(result.map(|text| page_lines(&text)));
                shared.notify.clone()
            };
            if let Some(notify) = notify {
                notify();
            }
        });
        Ok(())
    }

    fn scroll_by(&mut self, rows: isize) {
        let most = self.lines.len().saturating_sub(self.size.1 as usize);
        let to = (self.scroll as isize + rows).clamp(0, most as isize) as usize;
        if to != self.scroll {
            self.scroll = to;
            self.dirty = true;
        }
    }
}

impl Drop for BrowshEngine {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|running| !std::ptr::eq(running.as_ptr(), Arc::as_ptr(&self.running)));
        lock_server(&self.running).end();
    }
}

fn lock_server(server: &Mutex<Server>) -> MutexGuard<'_, Server> {
    server.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Kill the process group Browsh leads (it and the Firefox it started),
/// with SIGKILL.
#[cfg(unix)]
#[allow(unsafe_code)]
fn kill_group(child: &Child) {
    if let Ok(group) = libc::pid_t::try_from(child.id()) {
        // SAFETY: `killpg` takes plain integers. Browsh has not been
        // reaped, so its id still names the group it leads.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
}

/// Elsewhere only Browsh itself is ended.
#[cfg(not(unix))]
fn kill_group(_child: &Child) {}

/// A new directory holding the engine's configuration for Browsh (its
/// server on `port`), to set as its configuration home.
fn temporary_config(port: u16) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "rich-embed-browsh-{}-{n}-{nanos}",
            std::process::id()
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => {
                let written = write_config(&dir, port);
                if written.is_err() {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                return written.map(|()| dir);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

fn write_config(home: &Path, port: u16) -> io::Result<()> {
    let dir = home.join(CONFIG_HOME.1);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("config.toml"), config(port))
}

/// The request for `url`: the page as plain text. Spaces and control
/// characters in the address are percent-encoded, so that it stays one
/// request line.
pub(crate) fn request(server: &str, url: &str) -> String {
    let mut target = String::with_capacity(url.len());
    for c in url.chars() {
        if c == ' ' || c.is_control() {
            let mut bytes = [0u8; 4];
            for byte in c.encode_utf8(&mut bytes).bytes() {
                target.push_str(&format!("%{byte:02X}"));
            }
        } else {
            target.push(c);
        }
    }
    format!("GET /{target} HTTP/1.0\r\nHost: {server}\r\nX-Browsh-Raw-Mode: PLAIN\r\n\r\n")
}

/// Ask the server for `url`, retrying while it starts. With `own_port`
/// (the engine started Browsh on a port it chose), a port another user
/// holds is never asked (Linux).
fn fetch_page(server: &str, url: &str, own_port: bool) -> Result<String, String> {
    let start = Instant::now();
    let mut stream = loop {
        if own_port
            && let Some(uid) = listener_owner(server)
            && uid != crate::effective_uid()
        {
            return Err(format!(
                "another user's program listens at {server}: not asking it for the page"
            ));
        }
        match TcpStream::connect(server) {
            Ok(stream) => break stream,
            Err(error) if start.elapsed() > FETCH_TIMEOUT => {
                return Err(format!("Browsh is not answering at {server}: {error}"));
            }
            Err(_) => thread::sleep(Duration::from_millis(250)),
        }
    };
    let _ = stream.set_read_timeout(Some(FETCH_TIMEOUT));
    stream
        .write_all(request(server, url).as_bytes())
        .map_err(|error| error.to_string())?;
    let response = read_capped(&mut stream, MAX_PAGE)?;
    parse_response(&response)
}

/// All of `read`, if it is at most `cap` bytes.
pub(crate) fn read_capped(read: &mut impl Read, cap: usize) -> Result<Vec<u8>, String> {
    let mut response = Vec::new();
    read.take(cap as u64 + 1)
        .read_to_end(&mut response)
        .map_err(|error| error.to_string())?;
    if response.len() > cap {
        return Err(format!(
            "Browsh's answer is over {} MiB",
            cap / (1024 * 1024)
        ));
    }
    Ok(response)
}

/// The user whose socket listens at `server` (`127.0.0.1:port`), read
/// from `/proc/net/tcp` on Linux; `None` elsewhere, or when none does.
#[cfg(target_os = "linux")]
fn listener_owner(server: &str) -> Option<u32> {
    let port: u16 = server.rsplit_once(':')?.1.parse().ok()?;
    let table = std::fs::read_to_string("/proc/net/tcp").ok()?;
    listener_owner_in(&table, port)
}

#[cfg(not(target_os = "linux"))]
fn listener_owner(_server: &str) -> Option<u32> {
    None
}

/// [`listener_owner`] over the text of `/proc/net/tcp`: the owner of the
/// socket in state `0A` (listening) on a loopback or any address at `port`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn listener_owner_in(table: &str, port: u16) -> Option<u32> {
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (local, state, uid) = (fields.get(1)?, fields.get(3)?, fields.get(7)?);
        let (address, at) = local.split_once(':')?;
        let at = u16::from_str_radix(at, 16).ok()?;
        let raw = u32::from_str_radix(address, 16).ok()?;
        let loopback = raw == 0 || raw.to_le_bytes()[0] == 127 || raw.to_be_bytes()[0] == 127;
        (*state == "0A" && at == port && loopback).then(|| uid.parse().ok())?
    })
}

/// The body of an HTTP response, or why there is none.
pub(crate) fn parse_response(response: &[u8]) -> Result<String, String> {
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("an incomplete answer from Browsh")?;
    let head = String::from_utf8_lossy(&response[..split]);
    let body = &response[split + 4..];
    let mut lines = head.lines();
    let status = lines.next().unwrap_or_default();
    let code: u16 = status
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| format!("not an HTTP answer: {status}"))?;
    let chunked = lines.any(|line| {
        let line = line.to_ascii_lowercase();
        line.starts_with("transfer-encoding:") && line.contains("chunked")
    });
    let body = if chunked {
        dechunk(body)
    } else {
        body.to_vec()
    };
    let text = String::from_utf8_lossy(&body).into_owned();
    if (200..300).contains(&code) {
        Ok(text)
    } else {
        Err(format!("Browsh answered {code}: {}", text.trim()))
    }
}

/// A chunked body, joined.
fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(end) = body.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&body[..end]);
        let size = size.split(';').next().unwrap_or("0").trim();
        let Ok(size) = usize::from_str_radix(size, 16) else {
            break;
        };
        body = &body[end + 2..];
        if size == 0 || body.len() < size {
            out.extend_from_slice(&body[..size.min(body.len())]);
            break;
        }
        out.extend_from_slice(&body[..size]);
        body = body.get(size + 2..).unwrap_or_default();
    }
    out
}

/// A page's text as lines, with tabs and controls made harmless.
fn page_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| {
            line.chars()
                .map(|c| if c == '\t' { ' ' } else { c })
                .filter(|c| !c.is_control())
                .collect()
        })
        .collect()
}

impl WebEngine for BrowshEngine {
    fn open(&mut self, url: &str) -> io::Result<()> {
        if !self.history.is_empty() {
            self.history.truncate(self.at + 1);
        }
        self.history.push(url.to_string());
        self.at = self.history.len() - 1;
        self.fetch()
    }

    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        self.size = (columns, rows);
        self.scroll_by(0);
        self.dirty = true;
        Ok(())
    }

    fn input(&mut self, input: WebInput) -> io::Result<()> {
        let page = self.size.1.max(1) as isize;
        match input {
            WebInput::Key(key) => match key.code {
                KeyCode::Down | KeyCode::Char('j') => self.scroll_by(1),
                KeyCode::Up | KeyCode::Char('k') => self.scroll_by(-1),
                KeyCode::PageDown | KeyCode::Char(' ') => self.scroll_by(page),
                KeyCode::PageUp => self.scroll_by(-page),
                KeyCode::Home | KeyCode::Char('g') => self.scroll_by(isize::MIN / 2),
                KeyCode::End | KeyCode::Char('G') => self.scroll_by(isize::MAX / 2),
                _ => {}
            },
            WebInput::Mouse(mouse) => match mouse.kind {
                MouseKind::ScrollDown => self.scroll_by(3),
                MouseKind::ScrollUp => self.scroll_by(-3),
                _ => {}
            },
            WebInput::Paste(_) => {}
        }
        Ok(())
    }

    fn back(&mut self) -> io::Result<()> {
        if self.at == 0 {
            return Ok(());
        }
        self.at -= 1;
        self.fetch()
    }

    fn forward(&mut self) -> io::Result<()> {
        if self.at + 1 >= self.history.len() {
            return Ok(());
        }
        self.at += 1;
        self.fetch()
    }

    fn reload(&mut self) -> io::Result<()> {
        self.fetch()
    }

    fn poll(&mut self) -> Option<WebFrame> {
        if let Some(page) = lock(&self.shared).page.take() {
            self.loading = false;
            match page {
                Ok(lines) => {
                    self.lines = lines;
                    self.scroll = 0;
                }
                Err(error) => self.error = Some(error),
            }
            self.dirty = true;
        }
        if !std::mem::take(&mut self.dirty) {
            return None;
        }
        let lines = self
            .lines
            .iter()
            .skip(self.scroll)
            .take(self.size.1 as usize)
            .map(|line| vec![Segment::new(line.clone(), None)])
            .collect();
        Some(WebFrame::Cells {
            lines,
            cursor: None,
        })
    }

    fn state(&self) -> PageState {
        PageState {
            url: self.history.get(self.at).cloned().unwrap_or_default(),
            title: String::new(),
            loading: self.loading,
            can_go_back: self.at > 0,
            can_go_forward: self.at + 1 < self.history.len(),
            error: self.error.clone(),
            crashed: false,
        }
    }

    fn set_notify(&mut self, notify: Notify) {
        lock(&self.shared).notify = Some(notify);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich_intuituive::interact::Key;

    #[test]
    fn a_page_is_asked_for_as_plain_text() {
        assert_eq!(
            request("127.0.0.1:4333", "https://example.com"),
            "GET /https://example.com HTTP/1.0\r\nHost: 127.0.0.1:4333\r\n\
             X-Browsh-Raw-Mode: PLAIN\r\n\r\n"
        );
    }

    #[test]
    fn an_address_stays_one_request_line() {
        assert_eq!(
            request("127.0.0.1:4333", "https://a.example/x y\r\nX-Evil: 1\u{85}"),
            "GET /https://a.example/x%20y%0D%0AX-Evil:%201%C2%85 HTTP/1.0\r\n\
             Host: 127.0.0.1:4333\r\nX-Browsh-Raw-Mode: PLAIN\r\n\r\n"
        );
    }

    #[test]
    fn answers_are_read_plain_or_chunked() {
        let plain = b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nHello\nworld\n";
        assert_eq!(parse_response(plain).unwrap(), "Hello\nworld\n");
        let chunked =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nHello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked).unwrap(), "Hello world");
        let failed = b"HTTP/1.0 500 Internal Server Error\r\n\r\nno browser\n";
        assert_eq!(
            parse_response(failed).unwrap_err(),
            "Browsh answered 500: no browser"
        );
        assert!(parse_response(b"garbage").is_err());
    }

    #[test]
    fn answers_are_read_up_to_a_cap() {
        let mut small = &b"HTTP/1.0 200 OK\r\n\r\nhi"[..];
        assert!(read_capped(&mut small, 64).is_ok());
        let mut big = io::repeat(b'x').take(65);
        assert_eq!(
            read_capped(&mut big, 64).unwrap_err(),
            "Browsh's answer is over 0 MiB"
        );
        // An endless answer stops at the cap too.
        assert!(read_capped(&mut io::repeat(b'x'), 1024).is_err());
    }

    #[test]
    fn each_engine_gets_a_port_of_its_own() {
        let config = config(40_123);
        assert!(config.contains("port = 40123"), "{config}");
        assert!(config.contains("bind = \"127.0.0.1\""), "{config}");
        assert_ne!(free_port().unwrap(), 0);
    }

    #[test]
    fn the_listener_of_a_port_is_read_from_the_kernels_table() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid\n\
                     0: 0100007F:10E1 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1001\n\
                     1: 0100007F:1F90 0100007F:9C40 01 00000000:00000000 00:00000000 00000000  1000\n";
        assert_eq!(listener_owner_in(table, 4321), Some(1001));
        // Connected, not listening.
        assert_eq!(listener_owner_in(table, 8080), None);
        assert_eq!(listener_owner_in(table, 1), None);
    }

    #[test]
    fn the_page_scrolls_with_the_keys() {
        let mut engine = BrowshEngine::connect("127.0.0.1:9");
        engine.resize(20, 2).unwrap();
        lock(&engine.shared).page = Some(Ok(page_lines("one\ntwo\tx\nthree\nfour\x07")));
        let text = |frame: Option<WebFrame>| match frame {
            Some(WebFrame::Cells { lines, .. }) => lines
                .iter()
                .map(|line| line[0].text.clone())
                .collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(text(engine.poll()), ["one", "two x"]);
        assert!(engine.poll().is_none());
        engine
            .input(WebInput::Key(Key::parse("pagedown").unwrap()))
            .unwrap();
        assert_eq!(text(engine.poll()), ["three", "four"]);
        engine.input(WebInput::Key(Key::char('g'))).unwrap();
        assert_eq!(text(engine.poll()), ["one", "two x"]);
    }
}
