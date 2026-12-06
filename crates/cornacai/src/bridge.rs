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
//! - Reads are answered inside the workspace, without asking.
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
pub enum Review {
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

/// The error a refused write or command answers with.
fn refused(what: &str) -> RpcError {
    RpcError::new(
        RpcError::REQUEST_CANCELLED,
        format!("The user refused {what}."),
    )
}

impl Bridge {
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
        _cx: &RequestContext,
        request: ReadTextFileRequest,
    ) -> Result<ReadTextFileResponse, RpcError> {
        fs::read_text_file(&self.workspace, &request, &fs::FsOptions::default())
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
        if !self.ask(move |cx, generation| {
            ui.review_write(
                cx,
                generation,
                asking,
                &shown.session_id,
                &shown.path,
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
            Some(Review::Write { text, accepted }) => {
                let accepted_write =
                    WriteTextFileRequest::new(request.session_id.clone(), &request.path, text);
                let written =
                    fs::write_text_file_if(&self.workspace, &accepted_write, reviewed.as_deref());
                let what = match (&written, accepted) {
                    (Err(fs::WriteError::Changed { .. }), _) => format!(
                        "[yellow]Not written:[/] {shown_path} changed while the edit was \
                         reviewed. Nothing was overwritten."
                    ),
                    (Err(e), _) => format!(
                        "[red]Writing {shown_path} failed:[/] {}",
                        markup(&e.to_string())
                    ),
                    (Ok(_), (a, n)) if a == n => format!("[green]Wrote[/] {shown_path}"),
                    (Ok(_), (a, n)) => format!("[green]Wrote[/] {shown_path}: {a} of {n} hunks"),
                };
                self.notice(&request.session_id, what);
                written.map_err(RpcError::from)
            }
            Some(Review::Reject) | None => {
                self.notice(
                    &request.session_id,
                    format!("[yellow]Rejected[/] the write to {shown_path}"),
                );
                Err(refused("the write"))
            }
        }
    }

    fn create_terminal(
        &self,
        cx: &RequestContext,
        request: CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, RpcError> {
        if let Some(cwd) = &request.cwd {
            self.workspace.check(cwd)?;
        }
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        let shown = request.clone();
        let asking = cx.id().to_string();
        if !self.ask(move |cx, generation| ui.ask_command(cx, generation, asking, shown, tx)) {
            return Err(refused("the command"));
        }
        if self.answer(cx, &rx).unwrap_or(false) {
            self.terminals.create(&request)
        } else {
            self.notice(
                &request.session_id,
                format!(
                    "[yellow]Refused[/] the command {}",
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
        self.proxy.run(move || {
            if let Some(hub) = weak.upgrade() {
                ui.lost(&hub, generation, why);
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
