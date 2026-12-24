//! Cornacai (kor-NAH-kai: Portuguese *cornaca*, the elephant's rider and
//! guide, plus "AI"): a terminal client for coding agents that speak the
//! [Agent Client Protocol](https://agentclientprotocol.com) (ACP). You ride
//! and steer; the agent does the heavy lifting.
//!
//! **This crate is a binary first.** Its promise is the `cornacai` command
//! line, the files it reads and writes, and what it lets an agent do (see
//! [What is promised](#what-is-promised)). The library is the small part of
//! it a program uses to run Cornacai inside its own intuiTUIve setup, or
//! against a recorded agent: [`app`], [`Options`], [`Launch`] and
//! [`Handle`].
//!
//! It is intuiTUIve's showcase app for conversations, built on
//! [rs-rich-acp](rich_acp) (the protocol), intuiTUIve (the screen) and
//! rs-rich-embed (the shell pane), and written clean-room from the public
//! ACP specification. The user guide is [Cornacai][guide] on the docs site,
//! with [what the agent asks][asks], [privacy][privacy] and [using it as a
//! library][library]; the formats it promises are in
//! [`docs/formats`][formats]; the design is
//! [`docs/design/cornacai.md`][design].
//!
//! [guide]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/cornacai/
//! [asks]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/cornacai/#what-the-agent-asks
//! [privacy]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/cornacai/#privacy
//! [library]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/cornacai/#as-a-library
//! [formats]: https://github.com/buchochelliq-labs/rs-rich-cli/tree/cornacai-v0.1.2/docs/formats
//! [design]: https://buchochelliq-labs.github.io/rs-rich-cli/design/cornacai/
//!
//! # A conversation with a recorded agent
//!
//! rs-rich-acp's [`replay`](rich_acp::replay) plays a recorded transcript
//! as the agent, so the app runs with no agent installed:
//!
//! ```
//! use std::time::Duration;
//!
//! use cornacai::{Launch, Options, app};
//! use rich_acp::replay::Transcript;
//!
//! let transcript = Transcript::parse(r#"
//! {"client": {"method": "initialize"}}
//! {"agent": {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1, "agentInfo": {"name": "echo", "version": "1.0"}}}}
//! {"client": {"method": "session/new"}}
//! {"agent": {"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s1"}}}
//! "#).unwrap();
//! let launch = Launch::replay(transcript, Some(Duration::from_secs(10)));
//! let (app, _handle) = app(Options::new(launch, std::env::temp_dir()));
//! let mut driver = app.driver(80, 12);
//! let start = std::time::Instant::now();
//! while !driver.screen().plain().join("\n").contains("echo 1.0") {
//!     assert!(start.elapsed() < Duration::from_secs(10), "the agent never answered");
//!     driver.settle();
//!     std::thread::sleep(Duration::from_millis(10));
//! }
//! ```
//!
//! A real agent is [`Launch::command`]; the returned `App` runs with
//! `app.run()`, as the binary does.
//!
//! # A host program
//!
//! A program that already knows what it wants from an agent can use
//! Cornacai as the screen for that one job. [`Options::first_prompt`]
//! sends its prompt once the session is open, [`Options::start_mode`]
//! chooses the mode first, and [`Options::on_turn_end`] tells it how each
//! turn ended, with the agent's last message; it answers with [`Next`]: a
//! follow-up prompt, or closing the app. The host cannot answer a
//! permission prompt, a review or a sign-in: those stay the person's.
//! With none of them set, nothing is sent until the person sends it.
//! [`examples/plan_host.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/cornacai-v0.1.2/crates/cornacai/examples/plan_host.rs)
//! is such a program.
//!
//! # What is promised
//!
//! For 1.x (new things come in minors; nothing listed is removed or
//! changes meaning before 2.0):
//!
//! - **The command line:** its flags, the `--` form (`cornacai -- AGENT
//!   ARGS…`), and the exit codes: 0 done, 1 failed (the agent could not be
//!   chosen, the workspace or the configuration did not read), 2 a usage
//!   error. `cornacai --help` lists them.
//! - **The keymap ids** that `keys.toml` remaps (`session.new`,
//!   `session.reopen`, `tab.next`, `tab.previous`, `shell.toggle`,
//!   `log.show`, `app.quit`, `activity.show`, `tool.inspect`,
//!   `agent.restart`, `prompt.queue`, `queue.show`, `transcript.latest`,
//!   `mode.next`, `mode.choose`, `turn.cancel`): none renamed or removed.
//! - **`config.toml`** ([`docs/formats/cornacai-config.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/cornacai-config/)): the keys listed
//!   there keep their meaning. An unknown key warns and is ignored; a known
//!   key whose value does not read is an error.
//! - **`sessions.jsonl`** ([`docs/formats/cornacai-sessions.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/cornacai-sessions/), `"schema":
//!   1`): read by every 1.x, and fields a newer version adds are kept when
//!   an older one rewrites a line.
//! - **The permission model** ([what the agent asks][asks]): every write
//!   through Cornacai is reviewed, every command is asked about, every
//!   permission request is shown, every read is shown (and a
//!   secret-looking one asked about), and Cornacai keeps no allow-list.
//!   An auto-approve setting, if one is ever added, is off by default,
//!   scoped to a kind of request and the workspace, and never matches on
//!   the agent's title or option names.
//! - **Privacy** ([privacy]): no network connection of its own, no
//!   telemetry, and no conversation written to disk. Keeping
//!   conversations is opt-in ([`Options::keep_conversations`]).
//! - **The environment variables** below.
//!
//! **Not promised:** the text of `--sessions` and `--agents` (for people,
//! not scripts), the look of the screen, the agents Cornacai knows by
//! name, and the bounds under [Limits](#limits).
//!
//! The library's promise is what this documentation shows. [`Launch`] is
//! `#[non_exhaustive]`, made with [`Launch::command`] and
//! [`Launch::replay`]; [`Options`] has private fields and by-value
//! setters. [`TurnEnd`], [`Ended`] and [`Next`] are `#[non_exhaustive]`
//! too: a host program reads a [`TurnEnd`], and never builds one. `#[doc(hidden)]` items, the `__private` module and the
//! `__fake-agent` feature are for this crate's own binary and tests,
//! outside SemVer.
//!
//! # What runs
//!
//! **The agent** is its launch command, as configured or given (a
//! marketplace listing's command when the configuration names one), with
//! nothing added: its program found on `PATH` (with `PATHEXT` on Windows),
//! started in the workspace with Cornacai's whole environment (an agent
//! needs its API keys). Its standard input and output carry ACP; its
//! standard error goes to the agent log (F2, in memory). It starts with no
//! controlling terminal: on Unix in a session of its own, so neither it
//! nor what it runs can open `/dev/tty`, draw over the app or read keys;
//! on Windows with no console window. Its commands on pipes start the same
//! way; a command on a PTY (`--pty`) has a terminal of its own.
//!
//! **A terminal sign-in** runs the agent's launch command with the
//! method's arguments, given the terminal, after the prompt has shown the
//! exact command.
//!
//! **The shell pane** (Ctrl+T) runs your shell (`--shell`, `shell` in the
//! configuration, else `$SHELL`, else `sh`) on a PTY in the workspace, with
//! Cornacai's environment. Its output is drawn from the emulator's cells,
//! so no byte of it reaches the real terminal raw; nothing in it reaches
//! the agent.
//!
//! All tabs share one agent process: a restart (Ctrl+R) restarts it for
//! every tab.
//!
//! # Features
//!
//! | feature | default | what it adds |
//! |---|---|---|
//! | `__fake-agent` | | test-only, outside SemVer: the binary replays the transcripts `CORNACAI_FAKE_AGENT` names instead of starting an agent, and says so in `--version`. Never enable it in a build for users |
//!
//! No feature adds API.
//!
//! # Dependencies and SemVer
//!
//! [`app`] returns intuiTUIve's `App`, [`Launch::replay`] takes
//! rs-rich-acp's `Transcript`, and [`Options::shell_pane`] takes
//! rs-rich-embed's `TerminalPane`: a major of rs-rich-intuituive,
//! rs-rich-acp or rs-rich-embed is a major of this crate.
//! rs-rich-marketplace, rs-rich-ext, serde_json, toml, toml_edit and
//! pulldown-cmark are private. [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/cornacai-v0.1.2/crates/cornacai/tests/dependencies.rs) pins the set.
//!
//! # Environment
//!
//! Promised for 1.x:
//!
//! | variable | what it does |
//! |---|---|
//! | `XDG_CONFIG_HOME` | where `cornacai/config.toml` and `keys.toml` are, when absolute, on every system; else `~/.config`, and `%APPDATA%` on Windows |
//! | `XDG_STATE_HOME` | where `cornacai/sessions.jsonl` is, when absolute, on every system; else `~/.local/state`, and `%LOCALAPPDATA%` on Windows |
//! | `HOME` | the base of those defaults off Windows |
//! | `APPDATA`, `LOCALAPPDATA` | the bases on Windows |
//! | `SHELL` | the shell pane's shell, when none is configured |
//! | `PATH`, `PATHEXT` | where the agent's program is found |
//! | `RICH_PLUGIN_DIR` | where the marketplace's agents are recorded (rs-rich-marketplace's rule, shared with `rich plugin`) |
//!
//! Test-only, not promised: `CORNACAI_FAKE_AGENT` (read only with
//! `__fake-agent`).
//!
//! # Limits
//!
//! What an agent can make Cornacai keep is bounded. The values may change
//! in a minor; they are not constants of the API.
//!
//! | what | bound |
//! |---|---|
//! | an answer's or a thought's text | 8 MiB, then cut, with a notice |
//! | a tab's title from the agent | 120 characters |
//! | updates for a session not open yet | 1,000, then dropped, with a log line |
//! | a command's output | 16 MiB, whatever the agent asks for (rs-rich-acp's ceiling) |
//! | commands at once | 32 |
//! | requests handled at once (prompts open among them) | 64 (rs-rich-acp) |
//! | a message from the agent | 64 MiB (rs-rich-acp) |
//! | a write to review | 4 MiB of old or new text; a larger one is shown as statistics, to accept or reject whole |
//! | the agent log | 500 lines |
//! | a command's PTY | 120 × 40 |
//! | sessions kept | 200, the least recently used dropped first |
//! | a kept session's id | 1 KiB, with no control or format character; another is not kept |
//! | a kept title | 60 characters |
//! | the agent's words quoted in a prompt | 360 characters |
//! | the cancel grace | 3,600 s |
//!
//! Tabs are not bounded: they are opened by the user.

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod app;
mod ask;
mod bridge;
mod clean;
mod cli;
mod config;
mod links;
mod mention;
mod prompt;
mod session;
mod store;
mod terminals;
mod welcome;

pub use app::{Ended, Handle, Launch, Next, Options, TurnEnd, app};

/// The `cornacai` command line: what the binary runs. Outside SemVer;
/// the command line itself is the promise.
#[doc(hidden)]
pub fn __main() -> std::process::ExitCode {
    cli::main()
}

/// The crate's insides, for its own tests and fuzz targets. Outside
/// SemVer: any of it may change or go in any release.
#[doc(hidden)]
pub mod __private {
    pub mod testing {
        use std::time::Duration;

        use rich_acp::replay::ReplayError;
        use rich_intuituive::Driver;

        use crate::Handle;

        pub use crate::app::PROMPT_GUARD;

        /// Waits for the screen of `driver` to hold `text`, settling it;
        /// panics with the screen after `timeout`.
        pub fn wait_for(driver: &mut Driver, text: &str, timeout: Duration) {
            crate::app::wait_for(driver, text, timeout)
        }

        /// For a replay: waits for every transcript replayed so far to end,
        /// and says whether every step of each replayed (once).
        pub fn finish_replay(handle: &Handle) -> Option<Result<(), ReplayError>> {
            handle.finish_replay()
        }

        /// For a replay: whether every transcript replayed so far has ended.
        pub fn replay_finished(handle: &Handle) -> bool {
            handle.replay_finished()
        }

        /// Whether the agent has connected.
        pub fn connected(handle: &Handle) -> bool {
            handle.connection().is_some()
        }

        /// `config.toml`'s text read as Cornacai reads it: the error's
        /// message, or the warnings.
        pub fn parse_config(text: &str) -> Result<Vec<String>, String> {
            crate::config::Config::parse(text)
                .map(|config| config.warnings().iter().map(|w| w.text.clone()).collect())
                .map_err(|e| e.to_string())
        }

        /// A line of `sessions.jsonl` read as Cornacai reads it, written
        /// back as it would write it.
        pub fn session_line(line: &str) -> Option<String> {
            crate::store::reread_line(line)
        }

        /// Agent text as the terminal is given it: control characters
        /// neutralised.
        pub fn clean(text: &str) -> String {
            crate::clean::clean(text)
        }

        /// Agent text as a prompt shows it: hidden characters revealed.
        pub fn reveal(text: &str) -> String {
            crate::clean::reveal(text)
        }

        /// Agent Markdown with its links made safe to show.
        pub fn safe_links(markdown: &str) -> String {
            crate::links::safe_links(markdown)
        }

        /// A diff line as a review shows it, when it hides anything.
        pub fn reveal_line(line: &str) -> Option<String> {
            crate::clean::reveal_line(line)
        }

        /// Text printed outside the app, on one inert line.
        pub fn printable(text: &str) -> String {
            crate::clean::printable(text)
        }

        /// A command's PTY output, read as the agent is given it, keeping
        /// at most `limit` bytes.
        pub fn terminal_text(bytes: &[u8], limit: usize) -> String {
            let mut plain = crate::terminals::Plain::new(limit);
            plain.push(bytes);
            plain.into_text()
        }
    }
}
