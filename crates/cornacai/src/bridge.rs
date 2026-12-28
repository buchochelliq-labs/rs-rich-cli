//! The [`Client`] Cornacai gives rs-rich-acp: it hands everything to the
//! app's loop through intuiTUIve's [`Proxy`], and nothing in the UI
//! touches the connection's threads.
//!
//! - A `session/update` is applied on the app's thread, in arrival order.
//! - A permission request opens a prompt there and blocks its own thread
//!   (rs-rich-acp gives each request one) until the user answers.
//! - A write is shown as a diff to review, hunk by hunk; what the user
//!   accepted is written inside the workspace, and a write rejected whole
//!   is refused.
//! - A terminal command is asked about, then runs on [`AgentTerminals`]
//!   (pipes, or a PTY when the setting is on); its output, as the agent
//!   reads it, is shown in its tool call.
//! - Reads are answered inside the workspace, and each is noted in the
//!   session; a file whose name usually holds secrets (`.env`, `.ssh/`,
//!   `*.pem`, …) is read only if the user says so.
//! - When the agent goes, the app is told why (its exit status and last
//!   words), and its commands are ended.
//!
//! Each bridge belongs to one runtime (a connection; a restart makes a
//! new one): what it hands the app runs only while that runtime is the
//! current one, so a late update or prompt from an agent already replaced
//! is dropped.

use std::path::Path;
use std::sync::Weak;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use rich_acp::{
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalResponse, ProtocolError,
    ReadTextFileRequest, ReadTextFileResponse, ReleaseTerminalResponse, RequestContext,
    RequestPermissionRequest, RequestPermissionResponse, RpcError, SessionNotification,
    SessionUpdate, TerminalExitStatus, TerminalOutputResponse, TerminalRequest, Workspace,
    WriteTextFileRequest, WriteTextFileResponse, controls_execution, fs,
};
use rich_intuituive::{Ctx, Proxy};

use crate::app::{Hub, Ui};
use crate::clean::markup;
use crate::terminals::AgentTerminals;

/// What the user decided about a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Review {
    /// Write this text: the new text, or the hunks accepted of it.
    Write {
        /// The text to write.
        text: String,
        /// Hunks accepted, of how many.
        accepted: (usize, usize),
    },
    /// Write nothing.
    Reject,
}

/// The client end Cornacai hands to its connection.
pub(crate) struct Bridge {
    pub proxy: Proxy,
    pub ui: Ui,
    pub workspace: Workspace,
    pub terminals: AgentTerminals,
    /// Weak: the hub owns the connection, which owns this bridge, so a
    /// strong reference would keep the agent alive after the app is gone.
    pub hub: Weak<Hub>,
    /// The runtime this bridge belongs to.
    pub generation: u64,
}

/// The error for a path that no longer leads where it did when the user was
/// asked about it.
fn moved() -> RpcError {
    RpcError::internal("the path changed while the user was asked about it")
}

/// The error a refused write or command answers with.
fn refused(what: &str) -> RpcError {
    RpcError::new(
        RpcError::REQUEST_CANCELLED,
        format!("The user refused {what}."),
    )
}

impl Bridge {
    /// Whether `path`, resolved when the user was asked about it, still is
    /// the path itself: no folder on it was replaced by a symbolic link
    /// since. What is then done is done at `path`, not at the name the
    /// agent gave, which is not followed again.
    fn unmoved(&self, path: &Path) -> bool {
        self.workspace.check(path).is_ok_and(|now| now == path)
    }

    /// Runs `job` on the app's thread, if this runtime is still the
    /// current one when it gets there.
    fn run(&self, job: impl FnOnce() + Send + 'static) {
        let (hub, generation) = (self.hub.clone(), self.generation);
        self.proxy.run(move || {
            if hub.upgrade().is_some_and(|hub| hub.is_current(generation)) {
                job();
            }
        });
    }

    /// Opens a prompt on the app's thread, as [`run`](Self::run) runs a
    /// job; false when the app is gone. A prompt for a runtime already
    /// replaced is not opened, and its answer's sender, dropped with `job`,
    /// ends the request unanswered.
    fn ask(&self, job: impl FnOnce(&mut Ctx, u64) + Send + 'static) -> bool {
        let (hub, generation, ui) = (self.hub.clone(), self.generation, self.ui);
        self.proxy.run_with(move |cx| {
            // Nor once the agent has gone: its exit can reach the app
            // before its last request does.
            let lost = matches!(ui.link.get_untracked(), crate::app::Link::Lost(_));
            if !lost && hub.upgrade().is_some_and(|hub| hub.is_current(generation)) {
                job(cx, generation);
            }
        })
    }

    /// The user's answer to the prompt for request `cx`, or `None` when
    /// the prompt closed without one. When the agent withdraws the request
    /// meanwhile, the prompt is told, and no longer asks anything.
    fn answer<T>(&self, cx: &RequestContext, rx: &Receiver<T>) -> Option<T> {
        let mut withdrawn = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(answer) => return Some(answer),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {
                    if !withdrawn && cx.is_cancelled() {
                        withdrawn = true;
                        let (ui, generation) = (self.ui, self.generation);
                        let asking = cx.id().to_string();
                        self.proxy.run(move || ui.withdraw(generation, &asking));
                    }
                }
            }
        }
    }

    fn log(&self, line: String) {
        let ui = self.ui;
        // The log is the agent's whatever its runtime: kept.
        self.proxy.run(move || ui.log(line));
    }

    fn notice(&self, session: &rich_acp::SessionId, markup: String) {
        let (ui, session) = (self.ui, session.clone());
        self.run(move || ui.notice(&session, markup));
    }

    fn show_output(&self, request: &TerminalRequest) {
        if let Ok(out) = self.terminals.output(request) {
            let (ui, request) = (self.ui, request.clone());
            self.run(move || {
                ui.terminal_output(
                    &request.session_id,
                    &request.terminal_id.0,
                    out.output,
                    out.truncated,
                )
            });
        }
    }
}

/// How an agent ended, in words: its exit status, or that it closed its
/// output.
pub(crate) fn how_it_ended(status: Option<std::process::ExitStatus>) -> String {
    match status {
        Some(status) if status.success() => "it exited".to_string(),
        Some(status) => match status.code() {
            Some(code) => format!("it exited with code {code}"),
            None => "it was stopped by a signal".to_string(),
        },
        None => "it closed its connection".to_string(),
    }
}

impl rich_acp::Client for Bridge {
    fn session_update(&self, notification: SessionNotification) {
        if let SessionUpdate::SessionInfoUpdate(info) = &notification.update
            && let Some(title) = &info.title
            && let Some(hub) = self.hub.upgrade()
            && hub.is_current(self.generation)
        {
            hub.retitle(&notification.session_id, title);
        }
        let ui = self.ui;
        self.run(move || ui.route(notification));
    }

    fn request_permission(
        &self,
        cx: &RequestContext,
        request: RequestPermissionRequest,
    ) -> Result<RequestPermissionResponse, RpcError> {
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        let asking = cx.id().to_string();
        if !self.ask(move |cx, generation| ui.ask_permission(cx, generation, asking, request, tx)) {
            return Ok(RequestPermissionResponse::cancelled());
        }
        // The app gone, the prompt closed without an answer, or the
        // request withdrawn: the turn is over for this request.
        Ok(self
            .answer(cx, &rx)
            .unwrap_or_else(RequestPermissionResponse::cancelled))
    }

    fn read_text_file(
        &self,
        cx: &RequestContext,
        mut request: ReadTextFileRequest,
    ) -> Result<ReadTextFileResponse, RpcError> {
        let path = self.workspace.check(&request.path)?;
        if looks_secret(&path, self.workspace.cwd()) {
            let (tx, rx) = mpsc::channel();
            let (ui, session, shown) = (self.ui, request.session_id.clone(), path.clone());
            let asking = cx.id().to_string();
            let asked = self.ask(move |cx, generation| {
                ui.ask_read(cx, generation, asking, &session, &shown, tx)
            });
            if !asked || !self.answer(cx, &rx).unwrap_or(false) {
                self.notice(
                    &request.session_id,
                    format!(
                        "[warning]Refused[/] the read of {}",
                        markup(&display(&path, self.workspace.cwd()))
                    ),
                );
                return Err(refused("the read"));
            }
        }
        // The file asked about (or found to need no asking), whatever the
        // agent's name for it leads to now.
        if !self.unmoved(&path) {
            return Err(moved());
        }
        request.path = path.clone();
        let read = fs::read_text_file(&self.workspace, &request, &fs::FsOptions::default())?;
        let (ui, session, bytes) = (self.ui, request.session_id.clone(), read.content.len());
        self.run(move || ui.note_read(&session, &path, bytes));
        Ok(read)
    }

    fn write_text_file(
        &self,
        cx: &RequestContext,
        request: WriteTextFileRequest,
    ) -> Result<WriteTextFileResponse, RpcError> {
        let path = self.workspace.check(&request.path)?;
        // Read as the agent's own reads are: a regular file, bounded.
        let reading = ReadTextFileRequest::new(request.session_id.clone(), &path);
        let old = match fs::read_text_file(&self.workspace, &reading, &fs::FsOptions::default()) {
            Ok(read) => Some(read.content),
            Err(e) if e.code == RpcError::RESOURCE_NOT_FOUND => None,
            Err(_) if !is_text(&path) => {
                let shown = markup(&display(&request.path, self.workspace.cwd()));
                self.notice(
                    &request.session_id,
                    format!(
                        "[warning]Not written:[/] {shown} is not a text file (it is not UTF-8), \
                         and Cornacai writes text files only."
                    ),
                );
                return Err(RpcError::new(
                    RpcError::INVALID_PARAMS,
                    "The file is not a text file (not UTF-8): it can only be written as text.",
                ));
            }
            Err(e) => return Err(e),
        };
        // What the review is made against: the write happens only if the
        // file is still this.
        let reviewed = old.clone();
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        let shown = request.clone();
        let executes = controls_execution(&path);
        let asking = cx.id().to_string();
        let written = path.clone();
        if !self.ask(move |cx, generation| {
            ui.review_write(
                cx,
                generation,
                asking,
                &shown.session_id,
                &shown.path,
                &written,
                old,
                shown.content,
                executes,
                tx,
            )
        }) {
            return Err(refused("the write"));
        }
        let shown_path = markup(&display(&request.path, self.workspace.cwd()));
        match self.answer(cx, &rx) {
            Some(Review::Write { .. }) if !self.unmoved(&path) => {
                self.notice(
                    &request.session_id,
                    format!(
                        "[warning]Not written:[/] {shown_path} leads elsewhere than when the \
                         edit was reviewed."
                    ),
                );
                Err(moved())
            }
            Some(Review::Write { text, accepted }) => {
                let accepted_write =
                    WriteTextFileRequest::new(request.session_id.clone(), &path, text);
                let written =
                    fs::write_text_file_if(&self.workspace, &accepted_write, reviewed.as_deref());
                let what = match (&written, accepted) {
                    (Err(fs::WriteError::Changed { .. }), _) => format!(
                        "[warning]Not written:[/] {shown_path} changed while the edit was \
                         reviewed. Nothing was overwritten."
                    ),
                    (Err(e), _) => format!(
                        "[error]Writing {shown_path} failed:[/] {}",
                        markup(&e.to_string())
                    ),
                    (Ok(_), (a, n)) if a == n => format!("[success]Wrote[/] {shown_path}"),
                    (Ok(_), (a, n)) => format!("[success]Wrote[/] {shown_path}: {a} of {n} hunks"),
                };
                self.notice(&request.session_id, what);
                written.map_err(RpcError::from)
            }
            Some(Review::Reject) | None => {
                self.notice(
                    &request.session_id,
                    format!("[warning]Rejected[/] the write to {shown_path}"),
                );
                Err(refused("the write"))
            }
        }
    }

    fn create_terminal(
        &self,
        cx: &RequestContext,
        mut request: CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, RpcError> {
        let cwd = match &request.cwd {
            Some(cwd) => Some(self.workspace.check(cwd)?),
            None => None,
        };
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        let shown = request.clone();
        let asking = cx.id().to_string();
        if !self.ask(move |cx, generation| ui.ask_command(cx, generation, asking, shown, tx)) {
            return Err(refused("the command"));
        }
        if self.answer(cx, &rx).unwrap_or(false) {
            // In the directory asked about, as a write goes to its file.
            if cwd.as_deref().is_some_and(|cwd| !self.unmoved(cwd)) {
                return Err(moved());
            }
            request.cwd = cwd;
            self.terminals.create(&request)
        } else {
            self.notice(
                &request.session_id,
                format!(
                    "[warning]Refused[/] the command {}",
                    markup(&request.command_line())
                ),
            );
            Err(refused("the command"))
        }
    }

    fn terminal_output(
        &self,
        _cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<TerminalOutputResponse, RpcError> {
        let out = self.terminals.output(&request)?;
        let (ui, shown) = (self.ui, request.clone());
        let (text, cut) = (out.output.clone(), out.truncated);
        self.run(move || ui.terminal_output(&shown.session_id, &shown.terminal_id.0, text, cut));
        Ok(out)
    }

    fn wait_for_terminal_exit(
        &self,
        cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<TerminalExitStatus, RpcError> {
        let status = self.terminals.wait_for_exit(&request, cx)?;
        self.show_output(&request);
        Ok(status)
    }

    fn kill_terminal(
        &self,
        _cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<KillTerminalResponse, RpcError> {
        let killed = self.terminals.kill(&request)?;
        self.show_output(&request);
        Ok(killed)
    }

    fn release_terminal(
        &self,
        _cx: &RequestContext,
        request: TerminalRequest,
    ) -> Result<ReleaseTerminalResponse, RpcError> {
        self.show_output(&request);
        self.terminals.release(&request)
    }

    fn agent_log(&self, line: &str) {
        if let Some(hub) = self.hub.upgrade() {
            hub.agent_said(line);
        }
        self.log(crate::clean::clean(line));
    }

    fn protocol_error(&self, error: &ProtocolError) {
        self.log(format!("protocol error: {error}"));
    }

    fn disconnected(&self) {
        // Its commands have no one left to release them, whatever replaced
        // it.
        self.terminals.kill_all();
        let Some(hub) = self.hub.upgrade() else {
            return;
        };
        let Some(connection) = hub.connection_at(self.generation) else {
            return;
        };
        // An agent that closes its output usually exits a moment after.
        let ended = how_it_ended(connection.exit_status(Duration::from_millis(500)));
        drop(connection);
        let why = hub.with_agent_said(ended);
        let (ui, generation, weak) = (self.ui, self.generation, self.hub.clone());
        drop(hub);
        let proxy = self.proxy.clone();
        self.proxy.run(move || {
            if let Some(hub) = weak.upgrade() {
                ui.lost(&hub, &proxy, generation, why);
            }
        });
    }
}

/// `path` relative to `cwd` when it is under it.
pub(crate) fn display(path: &Path, cwd: &Path) -> String {
    path.strip_prefix(cwd)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

/// What a prompt adds after a path the agent names (console markup): where
/// a symbolic link on it leads, and whether it is outside the workspace.
/// Nothing for a plain path inside it.
pub(crate) fn where_it_is(path: &Path, cwd: &Path) -> String {
    let path = cwd.join(path);
    if elsewhere(&path, cwd) {
        return " [b][warning](outside the workspace)[/][/]".to_string();
    }
    let resolved = resolve(&path);
    let mut out = String::new();
    if let Some(target) = resolved.as_deref().filter(|r| *r != path) {
        out.push_str(&format!(" [b]→[/] {}", markup(&display(target, cwd))));
    }
    if !resolved.as_deref().unwrap_or(&path).starts_with(cwd) {
        out.push_str(" [b][warning](outside the workspace)[/][/]");
    }
    out
}

/// Whether the file at `path` decides what runs ([`controls_execution`]),
/// by its name or by where its symbolic links lead.
pub(crate) fn controls_what_runs(path: &Path, cwd: &Path) -> bool {
    let path = cwd.join(path);
    controls_execution(&path)
        || (!elsewhere(&path, cwd) && resolve(&path).is_some_and(|real| controls_execution(&real)))
}

/// Whether `path` is on a network share or a device the workspace is not
/// on: not looked at, since that alone would contact the machine it names
/// (as [`Workspace::check`] refuses it). Never on other systems than
/// Windows.
fn elsewhere(path: &Path, cwd: &Path) -> bool {
    use std::path::{Component, Prefix};
    let place = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => None,
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                Some([server, share].map(|s| s.to_string_lossy().to_lowercase()))
            }
            Prefix::DeviceNS(name) | Prefix::Verbatim(name) => {
                Some([String::new(), name.to_string_lossy().to_lowercase()])
            }
        },
        _ => None,
    };
    let at = place(path);
    at.is_some() && at != place(cwd)
}

/// `path` with its symbolic links resolved, for the part of it that
/// exists; `None` when nothing of it does.
fn resolve(path: &Path) -> Option<std::path::PathBuf> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut real = real;
            real.extend(rest.iter().rev());
            return Some(real);
        }
        rest.push(at.file_name()?.to_owned());
        at = at.parent()?;
    }
}

/// Whether the file at `path` is text: its first 8 KiB are UTF-8 (a
/// character cut at the end aside).
///
/// Only a regular file is opened: anything else (a FIFO, a device) counts
/// as text here, so the caller reports the read's own refusal instead of
/// blocking on an `open` that waits for a writer.
fn is_text(path: &Path) -> bool {
    use std::io::Read;
    if !std::fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
        return true;
    }
    let mut head = Vec::with_capacity(8192);
    let Ok(file) = std::fs::File::open(path) else {
        return true;
    };
    if file.take(8192).read_to_end(&mut head).is_err() {
        return true;
    }
    match std::str::from_utf8(&head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// Whether `path` names a file that usually holds secrets: `.env` and
/// `.env.*`, `.netrc`, anything under `.ssh`, `.aws` or `.gnupg`, keys and
/// certificates (`*.pem`, `*.key`) and SSH keys (`id_*`). Compared in lower
/// case, below the workspace `cwd`.
pub(crate) fn looks_secret(path: &Path, cwd: &Path) -> bool {
    let inside = path.strip_prefix(cwd).unwrap_or(path);
    let names: Vec<String> = inside
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let Some(file) = names.last() else {
        return false;
    };
    let dirs = &names[..names.len() - 1];
    dirs.iter()
        .any(|d| matches!(d.as_str(), ".ssh" | ".aws" | ".gnupg"))
        || file == ".env"
        || file.starts_with(".env.")
        || file == ".netrc"
        || file.ends_with(".pem")
        || file.ends_with(".key")
        || file.starts_with("id_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_looking_names_are_known() {
        let cwd = Path::new("/w");
        for name in [
            "/w/.env",
            "/w/.env.local",
            "/w/app/.ENV",
            "/w/.netrc",
            "/w/.ssh/config",
            "/w/.aws/credentials",
            "/w/.gnupg/pubring.kbx",
            "/w/certs/server.pem",
            "/w/tls.key",
            "/w/id_ed25519",
        ] {
            assert!(looks_secret(Path::new(name), cwd), "{name}");
        }
        for plain in [
            "/w/src/main.rs",
            "/w/environment.md",
            "/w/keys.rs",
            "/w/.envrc",
        ] {
            assert!(!looks_secret(Path::new(plain), cwd), "{plain}");
        }
        // The workspace's own name does not count.
        assert!(!looks_secret(
            Path::new("/home/me/.ssh/x/notes.md"),
            Path::new("/home/me/.ssh/x")
        ));
    }

    #[test]
    fn a_path_says_where_it_is() {
        let dir = std::env::temp_dir().join(format!("cornacai-where-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("w")).unwrap();
        let cwd = dir.join("w").canonicalize().unwrap();
        assert_eq!(where_it_is(&cwd.join("new.txt"), &cwd), "");
        let outside = cwd.parent().unwrap().join("other.txt");
        assert!(where_it_is(&outside, &cwd).contains("outside the workspace"));
        #[cfg(unix)]
        {
            std::fs::write(dir.join("target.txt"), "x").unwrap();
            std::os::unix::fs::symlink(dir.join("target.txt"), cwd.join("link.txt")).unwrap();
            let said = where_it_is(&cwd.join("link.txt"), &cwd);
            assert!(said.contains("→") && said.contains("target.txt"), "{said}");
            assert!(said.contains("outside the workspace"), "{said}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_file_that_is_not_utf8_is_not_text() {
        let dir = std::env::temp_dir().join(format!("cornacai-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.bin"), [0x89, b'P', b'N', b'G', 0xff, 0xfe]).unwrap();
        std::fs::write(dir.join("a.txt"), "héllo").unwrap();
        assert!(!is_text(&dir.join("a.bin")));
        assert!(is_text(&dir.join("a.txt")));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A FIFO is never opened to sniff it: with no writer, `open` would
    /// wait for ever.
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_not_opened_to_sniff_it() {
        let dir = std::env::temp_dir().join(format!("cornacai-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|status| status.success()) {
            std::fs::remove_dir_all(&dir).ok();
            return;
        }
        let (send, receive) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || send.send(is_text(&path)).ok());
        let answer = receive.recv_timeout(std::time::Duration::from_secs(5));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(answer, Ok(true), "is_text blocked on a FIFO");
    }
}
