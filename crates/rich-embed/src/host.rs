//! What runs behind a terminal pane: [`PtyHost`], and its two
//! implementations here, [`LocalPty`] (a program on this machine) and
//! [`ReplayHost`] (bytes played back, for tests and demos).
//!
//! A host starts the program at a size, carries bytes both ways and the
//! size when it changes, and says when the program has exited. Output is
//! read from the host's own thread into a buffer, and the host calls the
//! [`Notify`] it was given whenever there is something new: the pane then
//! reads it on the app's thread, between frames. An SSH session, a
//! container's exec stream or a remote shell is another implementation of
//! the same trait, passed to [`terminal_with`](crate::terminal_with).

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Called by a host, from any thread, when output arrives or the program
/// exits. It only schedules work: the pane reads the host on the app's
/// thread.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// How a program ended: its exit code, the signal that ended it, or why
/// it could not be waited for.
///
/// ```
/// use rich_embed::ExitStatus;
///
/// assert!(ExitStatus::with_code(0).success());
/// let status = ExitStatus::with_code(2);
/// assert_eq!((status.code(), status.to_string()), (2, "exited with code 2".into()));
/// let killed = ExitStatus::with_signal("Killed");
/// assert_eq!((killed.code(), killed.signal()), (1, Some("Killed")));
/// assert_eq!(killed.to_string(), "ended by signal Killed");
/// let lost = ExitStatus::with_wait_error("no such process");
/// assert_eq!(lost.to_string(), "could not be waited for: no such process");
/// ```
///
/// A signal's name is display text: [`LocalPty`] gives the platform's
/// description of it (`strsignal` on Unix, which depends on the locale),
/// not a stable identifier.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExitStatus {
    code: u32,
    end: End,
}

/// What ended a program, besides its exit code.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum End {
    Exited,
    Signal(String),
    WaitFailed(String),
}

impl ExitStatus {
    /// It exited with `code`.
    pub fn with_code(code: u32) -> ExitStatus {
        ExitStatus {
            code,
            end: End::Exited,
        }
    }

    /// It was ended by `signal` (its name, such as `"Terminated"`).
    pub fn with_signal(signal: impl Into<String>) -> ExitStatus {
        ExitStatus {
            code: 1,
            end: End::Signal(signal.into()),
        }
    }

    /// It could not be waited for, for `error`: whether and how it ended
    /// is not known. Its code is 1.
    pub fn with_wait_error(error: impl Into<String>) -> ExitStatus {
        ExitStatus {
            code: 1,
            end: End::WaitFailed(error.into()),
        }
    }

    /// The exit code (1 when a signal ended it, or it could not be waited
    /// for).
    pub fn code(&self) -> u32 {
        self.code
    }

    /// The signal that ended it, if one did.
    pub fn signal(&self) -> Option<&str> {
        match &self.end {
            End::Signal(signal) => Some(signal),
            _ => None,
        }
    }

    /// Why it could not be waited for, if it could not.
    pub fn wait_error(&self) -> Option<&str> {
        match &self.end {
            End::WaitFailed(error) => Some(error),
            _ => None,
        }
    }

    /// Whether it exited with code 0.
    pub fn success(&self) -> bool {
        self.code == 0 && self.end == End::Exited
    }

    /// portable-pty's status, as [`LocalPty`]'s waiter reads it.
    fn from_pty(status: &portable_pty::ExitStatus) -> ExitStatus {
        match status.signal() {
            Some(signal) => ExitStatus::with_signal(signal),
            None => ExitStatus::with_code(status.exit_code()),
        }
    }
}

impl fmt::Display for ExitStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.end {
            End::Signal(signal) => write!(f, "ended by signal {signal}"),
            End::WaitFailed(error) => write!(f, "could not be waited for: {error}"),
            End::Exited => write!(f, "exited with code {}", self.code),
        }
    }
}

/// Starts a program and carries its bytes and its size: what a terminal
/// pane talks to. Every method is called on the app's thread.
///
/// The trait is open: an SSH session, a container's exec stream or a test
/// implements it. A method added in a later minor release comes with a
/// default body, so an implementation keeps compiling. It has no `Send`
/// bound.
///
/// Errors are [`io::Error`]s. The kinds a pane expects are
/// [`WouldBlock`](io::ErrorKind::WouldBlock) (input full: nothing sent),
/// [`NotConnected`](io::ErrorKind::NotConnected) (not started) and
/// [`BrokenPipe`](io::ErrorKind::BrokenPipe) (the program has gone); the
/// pane shows any other error's text.
///
/// [`LocalPty`]'s docs promise its lifecycle; another host documents its
/// own.
pub trait PtyHost {
    /// Start the program on a screen `columns` x `rows` cells. Called once,
    /// when the pane is first laid out.
    fn start(&mut self, columns: u16, rows: u16) -> io::Result<()>;

    /// Send `bytes` to the program, as if typed. A host may refuse with
    /// [`io::ErrorKind::WouldBlock`] while the program's input is full
    /// (it is not reading it): nothing was sent, and the same bytes can be
    /// sent again later.
    fn write(&mut self, bytes: &[u8]) -> io::Result<()>;

    /// The pane is now `columns` x `rows` cells.
    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()>;

    /// The output that arrived since the last call; empty when there is
    /// none. Never blocks.
    fn read(&mut self) -> Vec<u8>;

    /// Call `notify` whenever output arrives or the program exits. Given
    /// once, before or after [`start`](Self::start); a host with something
    /// already waiting calls it at once.
    fn set_notify(&mut self, notify: Notify);

    /// How the program ended, once it has, and once the output it wrote
    /// before that has been [read](Self::read).
    fn exit_status(&mut self) -> Option<ExitStatus>;

    /// End the program. Also called when the pane goes away.
    fn kill(&mut self) -> io::Result<()>;
}

/// A program and its arguments, environment and directory, for
/// [`LocalPty`]. A string is a program name; an array or a vector is the
/// program and its arguments.
///
/// The program inherits the app's whole environment, with
/// `TERM=xterm-256color` and the variables set here on top.
///
/// ```
/// use std::ffi::OsStr;
///
/// use rich_embed::Command;
///
/// let command = Command::from(["git", "log", "--oneline"]).env("PAGER", "cat").cwd("/tmp");
/// assert_eq!(command.program(), "git");
/// assert_eq!(command.get_args().collect::<Vec<_>>(), ["log", "--oneline"]);
/// let envs: Vec<(&OsStr, &OsStr)> = command.get_envs().collect();
/// assert_eq!(envs, [(OsStr::new("PAGER"), OsStr::new("cat"))]);
/// assert_eq!(command.get_current_dir(), Some(std::path::Path::new("/tmp")));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    program: OsString,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    cwd: Option<PathBuf>,
}

impl Command {
    /// The program `program`, with no arguments yet.
    pub fn new(program: impl Into<OsString>) -> Command {
        Command {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
        }
    }

    /// Add one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<OsString>) -> Command {
        self.args.push(arg.into());
        self
    }

    /// Add several arguments, in order.
    #[must_use]
    pub fn args<I: IntoIterator<Item = S>, S: Into<OsString>>(mut self, args: I) -> Command {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Set `key` in the program's environment (it inherits the app's,
    /// with `TERM=xterm-256color`).
    #[must_use]
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Command {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Run in `dir` (default: the app's current directory).
    #[must_use]
    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Command {
        self.cwd = Some(dir.into());
        self
    }

    /// The program's name.
    pub fn program(&self) -> &OsStr {
        &self.program
    }

    /// The arguments, in order.
    pub fn get_args(&self) -> impl ExactSizeIterator<Item = &OsStr> {
        self.args.iter().map(OsString::as_os_str)
    }

    /// The variables set for the program, in the order they were set
    /// (a later one wins). The rest of its environment is the app's.
    pub fn get_envs(&self) -> impl ExactSizeIterator<Item = (&OsStr, &OsStr)> {
        self.env.iter().map(|(k, v)| (k.as_os_str(), v.as_os_str()))
    }

    /// The directory it runs in, if one was set (else the app's current
    /// directory when it starts).
    pub fn get_current_dir(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    fn builder(&self) -> CommandBuilder {
        let mut builder = CommandBuilder::new(&self.program);
        builder.args(&self.args);
        builder.env("TERM", "xterm-256color");
        for (key, value) in &self.env {
            builder.env(key, value);
        }
        match &self.cwd {
            Some(dir) => builder.cwd(dir),
            // portable-pty would start in the home directory.
            None => {
                if let Ok(dir) = std::env::current_dir() {
                    builder.cwd(dir);
                }
            }
        }
        builder
    }
}

impl From<&str> for Command {
    fn from(program: &str) -> Command {
        Command::new(program)
    }
}

impl From<String> for Command {
    fn from(program: String) -> Command {
        Command::new(program)
    }
}

impl<S: Into<OsString>, const N: usize> From<[S; N]> for Command {
    fn from(parts: [S; N]) -> Command {
        Command::from_parts(parts)
    }
}

impl<S: Into<OsString>> From<Vec<S>> for Command {
    fn from(parts: Vec<S>) -> Command {
        Command::from_parts(parts)
    }
}

impl Command {
    fn from_parts<S: Into<OsString>>(parts: impl IntoIterator<Item = S>) -> Command {
        let mut parts = parts.into_iter().map(Into::into);
        let program = parts.next().unwrap_or_default();
        Command::new(program).args(parts)
    }
}

/// Output kept for the pane at most, in bytes: past it the oldest goes,
/// so a program that floods a pane the app is not reading costs a bounded
/// amount of memory.
pub(crate) const MAX_BUFFERED: usize = 16 * 1024 * 1024;
/// Input held for a program that has not read it yet, in bytes: past it,
/// [`LocalPty::write`](PtyHost::write) refuses more.
pub(crate) const MAX_INPUT: usize = 1024 * 1024;
/// How long a program has to end once hung up on before it is killed.
const KILL_GRACE: Duration = Duration::from_secs(1);
/// How long what is left of its process group has to end, once the program
/// that was hung up on has.
#[cfg(unix)]
const GROUP_GRACE: Duration = Duration::from_millis(200);
/// How often the waiter looks whether the program has ended.
const WAIT_TURN: Duration = Duration::from_millis(20);

#[derive(Default)]
struct Output {
    buffer: VecDeque<u8>,
    /// The reader reached the end of the output.
    eof: bool,
    /// The reader is waiting for room ([`LocalPty::backpressure`]).
    paused: bool,
    /// The host is gone: a paused reader stops.
    closed: bool,
    /// When the program was hung up on ([`LocalPty::kill`]).
    hung_up: Option<Instant>,
    /// The waiter has reaped the program: its id may name another process
    /// now, so nothing is sent to it. Set under this lock in the same
    /// step as the reap.
    reaped: bool,
    /// The program's id, which names its process group on Unix.
    leader: Option<u32>,
    /// On Windows, the job object the program and what it starts are in:
    /// dropping it ends them all.
    #[cfg(windows)]
    tree: Option<win32job::Job>,
    /// On Windows, the program's own killer, in case its job object could
    /// not be made.
    #[cfg(windows)]
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    status: Option<ExitStatus>,
    notify: Option<Notify>,
}

impl Output {
    /// End the program and everything in its process group (its job
    /// object on Windows) at once, unless it has been reaped.
    fn end_tree(&mut self) {
        #[cfg(windows)]
        {
            drop(self.tree.take());
            if !self.reaped
                && let Some(killer) = &mut self.killer
            {
                let _ = killer.kill();
            }
        }
        if !self.reaped
            && let Some(leader) = self.leader
        {
            kill_group(leader);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notify outside the lock.
fn notify(shared: &Mutex<Output>) {
    let notify = lock(shared).notify.clone();
    if let Some(notify) = notify {
        notify();
    }
}

/// Every program a [`LocalPty`] started and has not seen end, for
/// [`end_all`](crate::end_all).
static RUNNING: Mutex<Vec<Weak<Mutex<Output>>>> = Mutex::new(Vec::new());

/// End every program a [`LocalPty`] started that is still running, with
/// its process group (job object), now: [`end_all`](crate::end_all)'s part.
pub(crate) fn end_all() {
    let all = std::mem::take(&mut *lock(&RUNNING));
    for output in all.iter().filter_map(Weak::upgrade) {
        lock(&output).end_tree();
    }
}

/// A program on this machine, on a PTY (ConPTY on Windows), through
/// portable-pty as rs-rich-record's tapes run theirs.
///
/// # Lifecycle
///
/// What follows is promised. The numbers are defaults that may change in
/// a minor release; the order of events does not.
///
/// - **Start.** Once, at [`start`](PtyHost::start) (a pane's first
///   layout), at the pane's size, at least 1 x 1. On Unix the program
///   calls `setsid`: it leads a session and a process group of its own.
///   On Windows it is put in a job object of its own as soon as it has
///   started, so what it starts is in the job too (what it starts in the
///   moment before is not). It inherits the app's whole environment, with
///   `TERM=xterm-256color` and the [`Command`]'s variables on top, and
///   runs in the [`Command`]'s directory, else the app's current one.
/// - **Threads.** Three per program: a writer, a reader and a waiter.
///   They are detached, and each ends on its own once the program has.
/// - **Resize.** Passed on until the program has exited.
/// - **Output.** Read on the reader thread. Up to 16 MiB unread is kept,
///   then the oldest is dropped; with [`backpressure`](Self::backpressure),
///   reading stops until there is room, and nothing is dropped.
/// - **Input.** Written on the writer thread, so a program that does not
///   read never blocks the app. Past 1 MiB unread,
///   [`write`](PtyHost::write) refuses with
///   [`WouldBlock`](io::ErrorKind::WouldBlock); a pane drops what is
///   refused.
/// - **Exit.** The waiter looks every 20 ms and reaps the program as soon
///   as it ends, so no zombie is left while the app runs. Its status is
///   reported after its last output: the waiter waits up to 500 ms for the
///   reader to reach the end, and as long as it takes while the reader is
///   paused for room.
/// - **Kill.** [`kill`](PtyHost::kill) hangs up on the program (SIGHUP, as
///   a terminal closing does). One still running 1 s later has its whole
///   process group killed with SIGKILL; when it ends before that, what is
///   left of its group is killed 200 ms after it, and its exit is reported
///   then. What moved to a group of its own (a shell's background job) only
///   gets the system's SIGHUP. On Windows the program's job
///   object is closed, which ends the program and everything in the job
///   at once. Once the program has been reaped, `kill` sends nothing: its
///   id may name another process by then.
/// - **Drop.** Calls `kill` and returns at once: nothing blocks the app's
///   thread. On Windows the job object closes with it.
/// - **[`end_all`](crate::end_all).** Kills every program still running,
///   with its process group (job object), at once.
/// - **The app exiting without `Drop` or `end_all`.** On Unix the kernel
///   closes the PTY and hangs up on the program's session; a program that
///   ignores SIGHUP, or a background job that left its group, lives on. On
///   Windows the job object closes with the app, ending the whole tree.
///
/// `LocalPty` is `Send`, not `Sync`: build it on any thread, and drive it
/// from one.
pub struct LocalPty {
    command: Command,
    shared: Arc<Mutex<Output>>,
    master: Option<Box<dyn MasterPty + Send>>,
    /// To the writer thread: a program that stops reading its input fills
    /// the PTY, and a write would then block the app.
    writer: Option<mpsc::Sender<Vec<u8>>>,
    /// Bytes sent to the writer thread and not yet written to the PTY.
    queued: Arc<AtomicUsize>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    /// Hold at most this much unread output, then stop reading.
    backpressure: Option<usize>,
}

impl fmt::Debug for LocalPty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let output = lock(&self.shared);
        f.debug_struct("LocalPty")
            .field("command", &self.command)
            .field("started", &self.master.is_some())
            .field("backpressure", &self.backpressure)
            .field("status", &output.status)
            .finish_non_exhaustive()
    }
}

impl LocalPty {
    /// A pane for `command`, started on a PTY (ConPTY on Windows) when the
    /// pane is first laid out.
    pub fn new(command: impl Into<Command>) -> LocalPty {
        LocalPty {
            command: command.into(),
            shared: Arc::default(),
            master: None,
            writer: None,
            queued: Arc::default(),
            killer: None,
            backpressure: None,
        }
    }

    /// Hold at most about `bytes` of output that has not been
    /// [read](PtyHost::read) (one read of the PTY more, at most 64 KiB);
    /// past it, stop reading the program's output until some is read, so
    /// its writes wait, as they do on a slow terminal. Nothing is dropped,
    /// at any limit (16 MiB's or more included): memory is bounded by the
    /// limit itself. Without this, output is never waited for: past 16 MiB
    /// unread, the oldest is dropped. For
    /// a reader that may fall behind and must not lose anything, such as a
    /// browser at the end of a network (rs-rich-web).
    #[must_use]
    pub fn backpressure(mut self, bytes: usize) -> LocalPty {
        self.backpressure = Some(bytes.max(1));
        self
    }

    fn size(columns: u16, rows: u16) -> PtySize {
        PtySize {
            rows: rows.max(1),
            cols: columns.max(1),
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

/// The job object that ends `child` and what it starts, on Windows.
#[cfg(windows)]
fn job_for(child: &dyn portable_pty::Child) -> Option<win32job::Job> {
    let handle = child.as_raw_handle()?;
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&limits).ok()?;
    job.assign_process(handle as isize).ok()?;
    Some(job)
}

impl PtyHost for LocalPty {
    fn start(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        if self.master.is_some() {
            return Ok(());
        }
        let pty = native_pty_system()
            .openpty(LocalPty::size(columns, rows))
            .map_err(io::Error::other)?;
        let mut child = pty
            .slave
            .spawn_command(self.command.builder())
            .map_err(io::Error::other)?;
        {
            let mut output = lock(&self.shared);
            output.leader = child.process_id();
            #[cfg(windows)]
            {
                output.tree = job_for(child.as_ref());
                output.killer = Some(child.clone_killer());
            }
        }
        lock(&RUNNING).push(Arc::downgrade(&self.shared));
        // The child holds the only other end: its exit ends the output.
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().map_err(io::Error::other)?;
        let mut writer = pty.master.take_writer().map_err(io::Error::other)?;
        let (input, keys) = mpsc::channel::<Vec<u8>>();
        let queued = Arc::clone(&self.queued);
        thread::spawn(move || {
            for bytes in keys {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    // Writes now fail as the program having gone.
                    queued.store(0, Ordering::SeqCst);
                    break;
                }
                queued.fetch_sub(bytes.len(), Ordering::SeqCst);
            }
        });
        self.writer = Some(input);
        self.killer = Some(child.clone_killer());
        self.master = Some(pty.master);

        let shared = Arc::clone(&self.shared);
        let limit = self.backpressure;
        thread::spawn(move || {
            let mut chunk = [0u8; 65536];
            loop {
                if let Some(limit) = limit
                    && !wait_for_room(&shared, limit)
                {
                    break;
                }
                let read = match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => read,
                };
                keep(&mut lock(&shared), &chunk[..read], limit.is_none());
                notify(&shared);
            }
            lock(&shared).eof = true;
            notify(&shared);
        });

        let shared = Arc::clone(&self.shared);
        thread::spawn(move || {
            // Polled rather than waited for, so that a program still
            // running a moment after it was hung up on (one that ignores
            // SIGHUP) is killed: the waiter never waits for ever.
            let mut killed = false;
            // When a program that was hung up on was first seen to have
            // exited.
            #[cfg(unix)]
            let mut left: Option<Instant> = None;
            let status = loop {
                {
                    // Reaped under the lock, and marked so in the same
                    // step: `kill` and `end_all` never signal an id that
                    // may have been reused.
                    let mut output = lock(&shared);
                    // Hung up on, and gone: what it started in its group
                    // may ignore SIGHUP, so the group is killed a moment
                    // later, before the program is reaped and its id can
                    // name another group.
                    #[cfg(unix)]
                    if !killed && output.hung_up.is_some() && output.leader.is_some_and(exited) {
                        if left.get_or_insert_with(Instant::now).elapsed() < GROUP_GRACE {
                            drop(output);
                            thread::sleep(WAIT_TURN);
                            continue;
                        }
                        output.end_tree();
                        killed = true;
                    }
                    let reaped = match child.try_wait() {
                        Ok(Some(status)) => Some(ExitStatus::from_pty(&status)),
                        Ok(None) => None,
                        Err(error) => Some(ExitStatus::with_wait_error(error.to_string())),
                    };
                    if let Some(status) = reaped {
                        output.reaped = true;
                        break status;
                    }
                    if !killed && output.hung_up.is_some_and(|at| at.elapsed() >= KILL_GRACE) {
                        output.end_tree();
                        killed = true;
                    }
                }
                thread::sleep(WAIT_TURN);
            };
            // What it wrote before exiting is still on its way through the
            // PTY: give the reader a moment to reach the end of it, so the
            // exit is reported after the last output. A reader paused for
            // room is not reading: its moment waits for it.
            let mut waited = 0;
            while waited < 50 {
                let (eof, paused) = {
                    let output = lock(&shared);
                    (output.eof, output.paused)
                };
                if eof {
                    break;
                }
                if !paused {
                    waited += 1;
                }
                thread::sleep(Duration::from_millis(10));
            }
            lock(&shared).status = Some(status);
            lock(&RUNNING).retain(|running| !std::ptr::eq(running.as_ptr(), Arc::as_ptr(&shared)));
            notify(&shared);
        });
        Ok(())
    }

    /// Refused with [`io::ErrorKind::WouldBlock`] while 1 MiB of input
    /// the program has not read is held (one write more at most), so a
    /// flood of pastes to a program that is not reading costs a bounded
    /// amount of memory. A pane drops what is refused.
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.writer.is_some() && self.queued.load(Ordering::SeqCst) >= MAX_INPUT {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "the program is not reading its input",
            ));
        }
        match &self.writer {
            Some(writer) => {
                self.queued.fetch_add(bytes.len(), Ordering::SeqCst);
                writer.send(bytes.to_vec()).map_err(|_| {
                    self.queued.store(0, Ordering::SeqCst);
                    io::Error::new(io::ErrorKind::BrokenPipe, "the program has gone")
                })
            }
            None => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "the program has not started",
            )),
        }
    }

    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        match &self.master {
            Some(master) => master
                .resize(LocalPty::size(columns, rows))
                .map_err(io::Error::other),
            None => Ok(()),
        }
    }

    fn read(&mut self) -> Vec<u8> {
        lock(&self.shared).buffer.drain(..).collect()
    }

    fn set_notify(&mut self, notify: Notify) {
        let waiting = {
            let mut output = lock(&self.shared);
            output.notify = Some(notify.clone());
            !output.buffer.is_empty() || output.status.is_some()
        };
        if waiting {
            notify();
        }
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        let output = lock(&self.shared);
        if output.buffer.is_empty() {
            output.status.clone()
        } else {
            None
        }
    }

    /// Hang up on the program (SIGHUP on Unix, as a terminal closing does;
    /// on Windows its job object is closed, ending it and what it started
    /// at once). One still running a second later, such as one that
    /// ignores SIGHUP, is killed with SIGKILL, with everything in its
    /// process group; what is left of the group of one that ended is killed
    /// 200 ms after it. Nothing is sent once the program has been reaped.
    fn kill(&mut self) -> io::Result<()> {
        let mut output = lock(&self.shared);
        if output.reaped || output.status.is_some() {
            return Ok(());
        }
        let Some(killer) = &mut self.killer else {
            return Ok(());
        };
        output.hung_up.get_or_insert_with(Instant::now);
        #[cfg(windows)]
        drop(output.tree.take());
        // Under the lock: the waiter cannot reap the program in between.
        killer.kill()
    }
}

impl Drop for LocalPty {
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
        let _ = self.kill();
        #[cfg(windows)]
        drop(lock(&self.shared).tree.take());
    }
}

/// Kill the process group the program leads (it called `setsid`, through
/// portable-pty), with SIGKILL.
#[cfg(unix)]
#[allow(unsafe_code)]
fn kill_group(leader: u32) {
    if let Ok(group) = libc::pid_t::try_from(leader) {
        // SAFETY: `killpg` takes plain integers. The leader has not been
        // reaped (the caller holds the lock the waiter reaps under, and
        // checked), so its id names its group.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
}

/// Whether the program `leader` has exited, without reaping it. `false`
/// where the system cannot say: it is then reaped at once, and what it
/// started is not looked for.
#[cfg(unix)]
#[allow(unsafe_code)]
fn exited(leader: u32) -> bool {
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_vendor = "apple"
    ))]
    {
        // SAFETY: a zeroed `siginfo_t` is a valid one, and `waitid` writes
        // only to it. `WNOWAIT` leaves the program to be reaped by its
        // waiter.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            // No signal number: it is still running.
            libc::waitid(libc::P_PID, leader as libc::id_t, &mut info, flags) == 0
                && info.si_signo != 0
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_vendor = "apple"
    )))]
    {
        let _ = leader;
        false
    }
}

/// On Windows the job object ends the tree.
#[cfg(not(unix))]
fn kill_group(_leader: u32) {}

/// Add `bytes` to the unread output. Without backpressure (`drop_oldest`),
/// past [`MAX_BUFFERED`] the oldest goes; with it, nothing is ever dropped:
/// the reader waits for room before reading more, so the buffer stays
/// within the limit and one read, whatever the limit.
fn keep(output: &mut Output, bytes: &[u8], drop_oldest: bool) {
    output.buffer.extend(bytes);
    if drop_oldest {
        let over = output.buffer.len().saturating_sub(MAX_BUFFERED);
        output.buffer.drain(..over);
    }
}

/// Wait until the unread output is under `limit`; `false` once the host
/// has gone.
fn wait_for_room(shared: &Mutex<Output>, limit: usize) -> bool {
    loop {
        {
            let mut output = lock(shared);
            if output.closed {
                return false;
            }
            output.paused = output.buffer.len() >= limit;
            if !output.paused {
                return true;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// What a [`ReplayHost`] was asked to do, and what it is to play: shared
/// with its [`ReplayHandle`]s.
#[derive(Default)]
struct Replay {
    /// Output to play once started.
    script: Vec<u8>,
    /// How it ends once the script has played, if it does.
    script_exit: Option<ExitStatus>,
    /// Output waiting to be read.
    pending: Vec<u8>,
    status: Option<ExitStatus>,
    started: Option<(u16, u16)>,
    written: Vec<u8>,
    sizes: Vec<(u16, u16)>,
    killed: bool,
    notify: Option<Notify>,
}

/// A host that plays bytes back instead of running anything: for tests,
/// demos and recordings. What it plays is given up front
/// ([`output`](Self::output), [`exit`](Self::exit)) or later through a
/// [`ReplayHandle`], which also sees what the pane sent it.
///
/// ```
/// use rich_embed::{ExitStatus, ReplayHost};
///
/// let host = ReplayHost::new().output("hello\r\n").exit(ExitStatus::with_code(0));
/// let handle = host.handle();
/// assert!(handle.written().is_empty());
/// ```
#[derive(Default)]
pub struct ReplayHost {
    state: Arc<Mutex<Replay>>,
}

impl fmt::Debug for Replay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Replay")
            .field("started", &self.started)
            .field("pending", &self.pending.len())
            .field("written", &self.written.len())
            .field("status", &self.status)
            .field("killed", &self.killed)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ReplayHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ReplayHost")
            .field(&*lock(&self.state))
            .finish()
    }
}

impl ReplayHost {
    /// A host with nothing to replay yet.
    pub fn new() -> ReplayHost {
        ReplayHost::default()
    }

    /// Play `bytes` as the program's output once it starts.
    #[must_use]
    pub fn output(self, bytes: impl AsRef<[u8]>) -> ReplayHost {
        lock(&self.state).script.extend_from_slice(bytes.as_ref());
        self
    }

    /// Exit with `status` once the output has played.
    #[must_use]
    pub fn exit(self, status: ExitStatus) -> ReplayHost {
        lock(&self.state).script_exit = Some(status);
        self
    }

    /// A handle to feed more output, end the program, and see what was
    /// sent to it. It may go to another thread.
    pub fn handle(&self) -> ReplayHandle {
        ReplayHandle {
            state: Arc::clone(&self.state),
        }
    }
}

/// Feeds a [`ReplayHost`] and reads back what it was sent.
#[derive(Clone)]
pub struct ReplayHandle {
    state: Arc<Mutex<Replay>>,
}

impl fmt::Debug for ReplayHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ReplayHandle")
            .field(&*lock(&self.state))
            .finish()
    }
}

impl ReplayHandle {
    fn notify(&self) {
        let notify = lock(&self.state).notify.clone();
        if let Some(notify) = notify {
            notify();
        }
    }

    /// Output from the program, now (it waits for the start if the host has
    /// not started yet).
    pub fn feed(&self, bytes: impl AsRef<[u8]>) {
        {
            let mut state = lock(&self.state);
            if state.started.is_some() {
                state.pending.extend_from_slice(bytes.as_ref());
            } else {
                state.script.extend_from_slice(bytes.as_ref());
            }
        }
        self.notify();
    }

    /// The program exits with `status`.
    pub fn exit(&self, status: ExitStatus) {
        {
            let mut state = lock(&self.state);
            if state.started.is_some() {
                state.status = Some(status);
            } else {
                state.script_exit = Some(status);
            }
        }
        self.notify();
    }

    /// Every byte the pane sent: keys, the mouse, pastes.
    pub fn written(&self) -> Vec<u8> {
        lock(&self.state).written.clone()
    }

    /// The bytes sent since the last call.
    pub fn take_written(&self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.state).written)
    }

    /// The size it started at, once it has.
    pub fn started(&self) -> Option<(u16, u16)> {
        lock(&self.state).started
    }

    /// Every resize after the start, as columns and rows.
    pub fn sizes(&self) -> Vec<(u16, u16)> {
        lock(&self.state).sizes.clone()
    }

    /// Whether it was killed.
    pub fn killed(&self) -> bool {
        lock(&self.state).killed
    }
}

impl PtyHost for ReplayHost {
    fn start(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        {
            let mut state = lock(&self.state);
            if state.started.is_some() {
                return Ok(());
            }
            state.started = Some((columns, rows));
            let script = std::mem::take(&mut state.script);
            state.pending.extend_from_slice(&script);
            state.status = state.script_exit.take();
        }
        self.handle().notify();
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        lock(&self.state).written.extend_from_slice(bytes);
        Ok(())
    }

    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        lock(&self.state).sizes.push((columns, rows));
        Ok(())
    }

    fn read(&mut self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.state).pending)
    }

    fn set_notify(&mut self, notify: Notify) {
        let waiting = {
            let mut state = lock(&self.state);
            state.notify = Some(notify.clone());
            !state.pending.is_empty() || state.status.is_some()
        };
        if waiting {
            notify();
        }
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        let state = lock(&self.state);
        if state.pending.is_empty() {
            state.status.clone()
        } else {
            None
        }
    }

    fn kill(&mut self) -> io::Result<()> {
        let mut state = lock(&self.state);
        state.killed = true;
        if state.status.is_none() && state.started.is_some() {
            state.status = Some(ExitStatus::with_signal("Killed"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A killer that counts its calls.
    #[derive(Debug, Clone, Default)]
    struct Counting(Arc<AtomicUsize>);

    impl ChildKiller for Counting {
        fn kill(&mut self) -> io::Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(self.clone())
        }
    }

    #[test]
    fn a_reaped_program_is_never_signalled() {
        // Reaped, its status not yet recorded (the waiter waits for the
        // reader, which may wait for room): its id may name another
        // process now, so `kill` sends nothing.
        let calls = Counting::default();
        let mut pty = LocalPty::new("x");
        pty.killer = Some(Box::new(calls.clone()));
        lock(&pty.shared).reaped = true;
        lock(&pty.shared).leader = Some(u32::MAX);
        pty.kill().unwrap();
        assert_eq!(calls.0.load(Ordering::SeqCst), 0);
        assert!(lock(&pty.shared).hung_up.is_none());
        // `end_all` neither: its group is not killed.
        lock(&pty.shared).end_tree();
        // Not reaped: hung up on, once.
        lock(&pty.shared).reaped = false;
        lock(&pty.shared).leader = None;
        pty.kill().unwrap();
        assert_eq!(calls.0.load(Ordering::SeqCst), 1);
        assert!(lock(&pty.shared).hung_up.is_some());
        drop(pty);
        assert_eq!(calls.0.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_wait_is_not_a_signal() {
        let status = ExitStatus::with_wait_error("gone");
        assert_eq!(status.signal(), None);
        assert_eq!(status.wait_error(), Some("gone"));
        assert!(!status.success());
        assert_eq!(status.to_string(), "could not be waited for: gone");
    }

    #[test]
    fn backpressure_never_drops_output_past_the_legacy_limit() {
        let chunk = vec![b'x'; 1 << 20];
        // With backpressure (here above 16 MiB), every byte is kept.
        let mut held = Output::default();
        for _ in 0..(MAX_BUFFERED / chunk.len() + 4) {
            keep(&mut held, &chunk, false);
        }
        assert_eq!(held.buffer.len(), MAX_BUFFERED + 4 * chunk.len());
        // Without it, the oldest go past 16 MiB, as before.
        let mut dropped = Output::default();
        for _ in 0..(MAX_BUFFERED / chunk.len() + 4) {
            keep(&mut dropped, &chunk, true);
        }
        assert_eq!(dropped.buffer.len(), MAX_BUFFERED);
    }
}
