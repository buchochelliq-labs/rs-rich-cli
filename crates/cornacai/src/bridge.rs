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
use std::sync::{Weak, mpsc};
use std::time::Duration;

use rich_acp::{
    CreateTerminalRequest, CreateTerminalResponse, Error, ReadTextFileRequest,
    ReadTextFileResponse, RequestPermissionRequest, RequestPermissionResponse, RpcError,
    SessionNotification, SessionUpdate, TerminalExitStatus, TerminalOutputResponse,
    TerminalRequest, Workspace, WriteTextFileRequest, WriteTextFileResponse, controls_execution,
    fs,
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
        if let SessionUpdate::Unknown { kind, value } = &notification.update
            && kind == "session_info_update"
            && let Some(title) = value.get("title").and_then(|t| t.as_str())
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
        request: RequestPermissionRequest,
    ) -> Result<RequestPermissionResponse, RpcError> {
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        if !self.ask(move |cx, generation| ui.ask_permission(cx, generation, request, tx)) {
            return Ok(RequestPermissionResponse::cancelled());
        }
        // The app gone, or the prompt closed without an answer: the turn
        // is over for this request.
        Ok(rx
            .recv()
            .unwrap_or_else(|_| RequestPermissionResponse::cancelled()))
    }

    fn read_text_file(
        &self,
        request: ReadTextFileRequest,
    ) -> Result<ReadTextFileResponse, RpcError> {
        fs::read_text_file(&self.workspace, &request)
    }

    fn write_text_file(
        &self,
        request: WriteTextFileRequest,
    ) -> Result<WriteTextFileResponse, RpcError> {
        let path = self.workspace.check(&request.path)?;
        let old = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        let shown = request.clone();
        let executes = controls_execution(&path);
        if !self.ask(move |cx, generation| {
            ui.review_write(
                cx,
                generation,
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
        match rx.recv() {
            Ok(Review::Write { text, accepted }) => {
                let written = fs::write_text_file(
                    &self.workspace,
                    &WriteTextFileRequest {
                        content: text,
                        ..request.clone()
                    },
                );
                let what = match (&written, accepted) {
                    (Err(e), _) => format!(
                        "[red]Writing {shown_path} failed:[/] {}",
                        markup(&e.message)
                    ),
                    (Ok(_), (a, n)) if a == n => format!("[green]Wrote[/] {shown_path}"),
                    (Ok(_), (a, n)) => format!("[green]Wrote[/] {shown_path}: {a} of {n} hunks"),
                };
                self.notice(&request.session_id, what);
                written
            }
            Ok(Review::Reject) | Err(_) => {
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
        request: CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, RpcError> {
        if let Some(cwd) = &request.cwd {
            self.workspace.check(cwd)?;
        }
        let (tx, rx) = mpsc::channel();
        let ui = self.ui;
        let shown = request.clone();
        if !self.ask(move |cx, generation| ui.ask_command(cx, generation, shown, tx)) {
            return Err(refused("the command"));
        }
        if rx.recv().unwrap_or(false) {
            self.terminals.create(&request)
        } else {
            let line = std::iter::once(request.command.as_str())
                .chain(request.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            self.notice(
                &request.session_id,
                format!("[yellow]Refused[/] the command {}", markup(&line)),
            );
            Err(refused("the command"))
        }
    }

    fn terminal_output(
        &self,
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
        request: TerminalRequest,
    ) -> Result<TerminalExitStatus, RpcError> {
        let status = self.terminals.wait_for_exit(&request)?;
        self.show_output(&request);
        Ok(status)
    }

    fn kill_terminal(&self, request: TerminalRequest) -> Result<(), RpcError> {
        self.terminals.kill(&request)?;
        self.show_output(&request);
        Ok(())
    }

    fn release_terminal(&self, request: TerminalRequest) -> Result<(), RpcError> {
        self.show_output(&request);
        self.terminals.release(&request)
    }

    fn agent_log(&self, line: &str) {
        if let Some(hub) = self.hub.upgrade() {
            hub.agent_said(line);
        }
        self.log(crate::clean::clean(line));
    }

    fn protocol_error(&self, error: &Error) {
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
