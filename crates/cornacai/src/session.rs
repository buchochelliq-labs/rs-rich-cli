//! A session's conversation as state on the app's thread: entries in the
//! order they arrived (the user's prompts, the agent's answers and
//! thoughts, tool calls, notices), the plan, the mode and the title.
//!
//! [`Session::apply`] turns one `session/update` into changes of signals:
//! a chunk appends to the open message's document (which the transcript
//! draws with intuiTUIve's streaming `markdown` node, so only its last
//! block renders again), a `tool_call` adds an entry, a `tool_call_update`
//! patches it (`ToolCall::apply`), a `plan` replaces the plan whole.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rich_acp::{
    AvailableCommand, ContentBlock, ContentChunk, PlanEntry, PlanEntryStatus, SessionId,
    SessionMode, SessionUpdate, ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate,
    ToolKind, UsageUpdate,
};
use rich_intuituive::prelude::*;

use crate::clean::clean;

/// The most of an answer's or a thought's text kept, in bytes: past it the
/// rest is dropped, and the entry says so.
const ENTRY_BYTES: usize = 8 << 20;

/// What an entry cut at [`ENTRY_BYTES`] ends with.
const CUT_NOTE: &str = "\n\n*[Cut at 8 MiB: the rest of this is not shown.]*\n";

/// The longest title a tab shows, in characters.
const TITLE_CHARS: usize = 120;

/// One entry of a conversation.
#[derive(Clone)]
pub(crate) enum Entry {
    /// The user's prompt, as typed, and the files it mentions.
    User {
        /// The prompt.
        text: String,
        /// The `@` mentions sent as resource links.
        mentions: Vec<String>,
        /// Whether the host program sent it, not the person
        /// (`Options::first_prompt`, a follow-up from `on_turn_end`).
        host: bool,
    },
    /// The agent's answer (Markdown), growing as chunks arrive.
    Agent {
        /// The message id chunks carry, if any.
        message_id: Option<String>,
        /// The text so far.
        doc: Signal<String>,
    },
    /// The agent's reasoning, folded.
    Thought {
        /// The message id chunks carry, if any.
        message_id: Option<String>,
        /// The text so far.
        doc: Signal<String>,
        /// Whether it is unfolded.
        open: Signal<bool>,
    },
    /// A tool call, folded, its title and status following its updates.
    Tool {
        /// The call, with every update applied.
        call: Signal<ToolCall>,
        /// Whether it is unfolded.
        open: Signal<bool>,
    },
    /// Something Cornacai says: a turn's end, an error, a write applied.
    /// Console markup, already escaped.
    Notice(String),
    /// Files the agent read through Cornacai, one after another: each as
    /// console markup, already escaped.
    Reads(Vec<String>),
    /// A line of a conversation shown from Cornacai's own record (a tool
    /// call's header): plain text.
    Kept(String),
}

/// Where a session's prompt turn is. A turn ends only when the agent
/// answers its `session/prompt` (or the agent goes): asking it to cancel,
/// and the time that passes after, do not end it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Turn {
    /// No prompt is running.
    #[default]
    Idle,
    /// A prompt is running.
    Running,
    /// `session/cancel` was sent; the turn has not ended yet.
    Cancelling,
    /// The cancel's grace period passed and the turn has still not ended.
    Stalled,
}

/// A follow-up prompt queued for a session, not sent yet.
#[derive(Clone, Debug)]
pub(crate) struct Queued {
    /// The prompt as typed.
    pub text: String,
    /// The `@` mentions it had when queued, as resource links: the files
    /// are named then; the agent reads them when it gets the prompt.
    pub links: Vec<ContentBlock>,
}

/// One session: its id (once `session/new` answers), its title and its
/// conversation. `Copy`: every field is a signal.
#[derive(Clone, Copy)]
pub(crate) struct Session {
    /// A key that never changes, for the views.
    pub key: u64,
    /// The agent's id for it, once known.
    pub id: Signal<Option<SessionId>>,
    /// Its title: the agent's (`session_info_update`), else "Session N".
    pub title: Signal<String>,
    /// The conversation.
    pub entries: Signal<Vec<Entry>>,
    /// The agent's plan, replaced whole.
    pub plan: Signal<Vec<PlanEntry>>,
    /// The current mode's id.
    pub mode: Signal<Option<String>>,
    /// The modes the agent offers for it, from `session/new` or
    /// `session/load`.
    pub modes: Signal<Vec<SessionMode>>,
    /// The modes Shift+Tab steps through, by id: the one the session
    /// started in, plan mode, and those picked with Alt+M since. Another
    /// mode (one that may stop the agent asking) is reached with Alt+M
    /// first.
    pub(crate) cycle: Signal<Vec<String>>,
    /// What the user was asked this session, so a change the agent made
    /// without asking can say so.
    pub(crate) asks: Signal<Asks>,
    /// Whether `session/load` is replaying its history: what arrives then
    /// was decided before.
    pub(crate) replaying: Signal<bool>,
    /// Whether a turn is running (or the session is being opened).
    pub busy: Signal<bool>,
    /// The prompt turn's state.
    pub(crate) turn: Signal<Turn>,
    /// The running turn's number, unique in the app: what a turn's end is
    /// checked against, so an old turn's end cannot end a newer one.
    pub(crate) turn_id: Signal<u64>,
    /// The session's id under an agent that has since gone, kept to reopen
    /// it when the agent restarts.
    pub(crate) previous: Signal<Option<SessionId>>,
    /// Whether the agent is replaying the history of a session reopened
    /// after a restart: the conversation is on screen already, so what
    /// arrives is not shown again.
    pub(crate) restoring: Signal<bool>,
    /// Whether its tab was closed: nothing more is sent from it, as there
    /// is nowhere to show an answer.
    pub(crate) closed: Signal<bool>,
    /// The prompt being written.
    pub prompt: Signal<String>,
    /// Terminal output by terminal id, as the agent last read it.
    pub terminals: Signal<HashMap<String, String>>,
    /// The terminals whose output was cut to their byte limit before
    /// Cornacai read it: their start is gone.
    pub(crate) cut: Signal<HashSet<String>>,
    /// Whether the transcript follows its end; when not, how many entries
    /// had arrived when the reader last saw the end.
    pub(crate) follow: Signal<bool>,
    pub(crate) seen: Signal<usize>,
    /// The transcript's first row in view, kept across tab switches.
    pub(crate) offset: Signal<u64>,
    /// An entry to bring to the top of the transcript.
    pub(crate) reveal: Signal<Option<usize>>,
    /// The tool call chosen in the activity list, by entry: entries are
    /// only ever added, so an index keeps naming the same one as it
    /// updates.
    pub(crate) selected: Signal<Option<usize>>,
    /// The tool calls a permission prompt is open for now.
    pub(crate) asking: Signal<HashSet<String>>,
    /// Follow-ups to send, in order, one turn at a time.
    pub(crate) queue: Signal<Vec<Queued>>,
    /// Why the queue waits for the user, when it does: a turn that did
    /// not end normally, or the agent gone.
    pub(crate) paused: Signal<Option<String>>,
    /// The context's use and the cost so far, as the agent last said
    /// (`usage_update`).
    pub(crate) usage: Signal<Option<UsageUpdate>>,
    /// The slash commands the agent offers (`available_commands_update`).
    pub(crate) commands: Signal<Vec<AvailableCommand>>,
    /// Whether the plan is shown step by step or on one line, once the
    /// user has said (F6); `None`: as Cornacai sees fit.
    pub(crate) plan_pin: Signal<Option<bool>>,
    /// The tool calls that were still open when their turn ended, was
    /// cancelled, or the agent went: they no longer run, whatever their
    /// last status says. By tool call id, with why.
    pub(crate) stopped: Signal<HashMap<String, &'static str>>,
    /// When each tool call was first seen and when it ended, for its
    /// duration.
    pub(crate) timing: Signal<HashMap<String, (Instant, Option<Instant>)>>,
    /// Each tool call's entry, by tool call id (the last, if an id comes
    /// twice): found without walking a long conversation, so a call costs
    /// the same however many came before it.
    tools: Signal<HashMap<String, Signal<ToolCall>>>,
}

/// What the user was asked in a session, and what they chose.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Asks {
    /// The tool calls a permission prompt was shown for.
    pub asked: HashSet<String>,
    /// The files whose write was reviewed (`fs/write_text_file`) since
    /// the user's last prompt.
    pub reviewed: HashSet<PathBuf>,
    /// The "always" options chosen: the tool's kind and the option's name.
    pub always: Vec<(ToolKind, String)>,
    /// For each change made without the user being asked, by tool call id:
    /// why, in words (plain text).
    pub unasked: HashMap<String, String>,
}

impl Session {
    /// A new session, keyed `key`, titled "Session N". Call on the app's
    /// thread.
    pub fn new(key: u64) -> Session {
        Session {
            key,
            id: signal(None),
            title: signal(format!("Session {}", key + 1)),
            entries: signal(Vec::new()),
            plan: signal(Vec::new()),
            mode: signal(None),
            modes: signal(Vec::new()),
            cycle: signal(Vec::new()),
            asks: signal(Asks::default()),
            replaying: signal(false),
            busy: signal(false),
            turn: signal(Turn::Idle),
            turn_id: signal(0),
            previous: signal(None),
            restoring: signal(false),
            closed: signal(false),
            prompt: signal(String::new()),
            terminals: signal(HashMap::new()),
            cut: signal(HashSet::new()),
            follow: signal(true),
            seen: signal(0),
            offset: signal(0),
            reveal: signal(None),
            selected: signal(None),
            asking: signal(HashSet::new()),
            queue: signal(Vec::new()),
            paused: signal(None),
            usage: signal(None),
            commands: signal(Vec::new()),
            plan_pin: signal(None),
            stopped: signal(HashMap::new()),
            timing: signal(HashMap::new()),
            tools: signal(HashMap::new()),
        }
        .watched()
    }

    /// While the transcript follows its end, everything in it has been
    /// seen.
    fn watched(self) -> Session {
        let (follow, seen, entries) = (self.follow, self.seen, self.entries);
        watch(
            move || (follow.get(), entries.with(Vec::len)),
            move |(follow, len), _| {
                if follow {
                    seen.set(len);
                }
            },
        );
        self
    }

    /// Stops the queue, `why`, when it holds anything; an earlier reason
    /// stands.
    pub(crate) fn pause_queue(&self, why: &str) {
        if self.queue.with_untracked(|q| !q.is_empty()) && self.paused.get_untracked().is_none() {
            self.paused.set(Some(why.to_string()));
        }
    }

    /// How many entries arrived since the reader left the end: none while
    /// it follows. Streaming into an answer already there is not counted.
    pub(crate) fn unseen(&self) -> usize {
        if self.follow.get() {
            return 0;
        }
        self.entries.with(Vec::len).saturating_sub(self.seen.get())
    }

    /// Add an entry at the end.
    pub fn push(&self, entry: Entry) {
        self.entries.update(|entries| entries.push(entry));
    }

    /// Add a notice (console markup).
    pub fn notice(&self, markup: impl Into<String>) {
        self.push(Entry::Notice(markup.into()));
    }

    /// Apply one `session/update`.
    pub fn apply(&self, update: SessionUpdate) {
        match update {
            SessionUpdate::AgentMessageChunk(chunk) => self.chunk(chunk, false),
            SessionUpdate::AgentThoughtChunk(chunk) => self.chunk(chunk, true),
            SessionUpdate::UserMessageChunk(chunk) => {
                let text = chunk_text(&chunk.content);
                let appended = self
                    .entries
                    .with_untracked(|entries| matches!(entries.last(), Some(Entry::User { .. })));
                if appended {
                    self.entries.update(|entries| {
                        if let Some(Entry::User { text: t, .. }) = entries.last_mut() {
                            t.push_str(&text);
                        }
                    });
                } else {
                    self.push(Entry::User {
                        text,
                        mentions: Vec::new(),
                        host: false,
                    });
                }
            }
            SessionUpdate::ToolCall(call) => {
                let id = call.tool_call_id.0.clone();
                self.clock(&id, &call.status);
                if let Some(slot) = self.tool(&id) {
                    slot.set(call);
                } else {
                    self.push_tool(call);
                }
                self.note_unasked(&id);
            }
            SessionUpdate::ToolCallUpdate(update) => {
                self.update_tool(&update);
                let id = &update.tool_call_id.0;
                if let Some(call) = self.tool(id) {
                    self.clock(id, &call.with_untracked(|c| c.status.clone()));
                }
                self.note_unasked(id);
            }
            SessionUpdate::Plan(plan) => self.plan.set(plan.entries),
            SessionUpdate::CurrentModeUpdate(mode) => {
                self.mode.set(Some(mode.current_mode_id.0));
            }
            SessionUpdate::SessionInfoUpdate(info) => {
                if let Some(title) = &info.title {
                    self.title.set(title_of(title));
                }
            }
            SessionUpdate::UsageUpdate(usage) => self.usage.set(Some(usage)),
            SessionUpdate::AvailableCommandsUpdate(update) => {
                self.commands.set(update.available_commands);
            }
            _ => {}
        }
    }

    /// Notes when tool call `id` was first seen, and when it ended.
    fn clock(&self, id: &str, status: &ToolCallStatus) {
        let ended = matches!(status, ToolCallStatus::Completed | ToolCallStatus::Failed);
        let known = self.timing.with_untracked(|t| t.get(id).copied());
        match known {
            None => {
                let now = Instant::now();
                self.timing.update(|t| {
                    t.insert(id.to_string(), (now, ended.then_some(now)));
                });
            }
            Some((start, None)) if ended => {
                let now = Instant::now();
                self.timing.update(|t| {
                    t.insert(id.to_string(), (start, Some(now)));
                });
            }
            Some(_) => {}
        }
    }

    /// How long tool call `id` took, once it has ended.
    pub(crate) fn took(&self, id: &str) -> Option<Duration> {
        self.timing.with(|t| match t.get(id) {
            Some((start, Some(end))) => Some(end.duration_since(*start)),
            _ => None,
        })
    }

    /// The turn is over (it ended, was cancelled, or the agent went):
    /// every tool call still pending or running stopped with it, `why`.
    /// Its spinner stops, and its card says so.
    pub(crate) fn stop_open_calls(&self, why: &'static str) {
        let open: Vec<String> = self.entries.with_untracked(|entries| {
            entries
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Tool { call, .. } => call.with_untracked(|c| {
                        matches!(
                            c.status,
                            ToolCallStatus::Pending | ToolCallStatus::InProgress
                        )
                        .then(|| c.tool_call_id.0.clone())
                    }),
                    _ => None,
                })
                .collect()
        });
        let fresh: Vec<String> = self
            .stopped
            .with_untracked(|s| open.into_iter().filter(|id| !s.contains_key(id)).collect());
        if !fresh.is_empty() {
            self.stopped.update(|s| {
                for id in fresh {
                    s.insert(id, why);
                }
            });
        }
    }

    /// Why tool call `id` no longer runs though its status says it does,
    /// if so (subscribing).
    pub(crate) fn stopped_why(&self, id: &str) -> Option<&'static str> {
        self.stopped.with(|s| s.get(id).copied())
    }

    /// The plan's steps done and in all, and the step to show on one
    /// line: the one in progress, else the first not done, else the last.
    pub(crate) fn plan_line(&self) -> Option<(usize, usize, String)> {
        self.plan.with(|plan| {
            let total = plan.len();
            if total == 0 {
                return None;
            }
            let done = plan
                .iter()
                .filter(|e| e.status == PlanEntryStatus::Completed)
                .count();
            let step = plan
                .iter()
                .find(|e| e.status == PlanEntryStatus::InProgress)
                .or_else(|| plan.iter().find(|e| e.status != PlanEntryStatus::Completed))
                .or(plan.last())
                .map(|e| clean(&e.content).replace('\n', " "))
                .unwrap_or_default();
            Some((done, total, step))
        })
    }

    /// Patch the tool call `update` names, or add it if it is new.
    pub fn update_tool(&self, update: &ToolCallUpdate) {
        match self.tool(&update.tool_call_id.0) {
            Some(call) => call.update(|call| call.apply(update)),
            None => self.push_tool(ToolCall::from_update(update)),
        }
    }

    /// The modes `session/new` or `session/load` gave: the current one,
    /// and the list, kept unless the answer has none.
    pub fn set_modes(&self, modes: rich_acp::SessionModeState) {
        if !modes.available_modes.is_empty() {
            self.modes.set(modes.available_modes);
        }
        let current = modes.current_mode_id.0;
        // The cycle starts from the mode the session opened in, and the
        // agent's plan mode.
        if self.cycle.with_untracked(Vec::is_empty) {
            let mut cycle = vec![current.clone()];
            self.modes.with_untracked(|all| {
                cycle.extend(
                    all.iter()
                        .filter(|m| is_plan(m) && m.id.0 != current)
                        .map(|m| m.id.0.clone()),
                )
            });
            self.cycle.set(cycle);
        }
        self.mode.set(Some(current));
    }

    /// Mode `id` was picked by hand: Shift+Tab steps through it from now
    /// on.
    pub(crate) fn picked_mode(&self, id: &str) {
        if !self.cycle.with_untracked(|c| c.iter().any(|m| m == id)) {
            self.cycle.update(|c| c.push(id.to_string()));
        }
    }

    /// Whether mode `id` is one the session started in or plan mode: any
    /// other is shown in the warning style.
    pub(crate) fn usual_mode(&self, id: &str) -> bool {
        let first = self.cycle.with(|c| c.first().is_some_and(|m| m == id));
        first
            || self
                .modes
                .with(|all| all.iter().any(|m| m.id.0 == id && is_plan(m)))
    }

    /// The current mode, as the agent names it (its id when it gave no
    /// name), subscribing to it.
    pub fn mode_name(&self) -> Option<String> {
        let id = self.mode.get()?;
        Some(self.modes.with(|modes| mode_name(modes, &id)))
    }

    /// When tool call `id` has just finished changing files (it carries a
    /// diff) and the user was not asked about it, note why: the session's
    /// mode, or an "always" chosen earlier. Not for a replayed history.
    fn note_unasked(&self, id: &str) {
        let Some(call) = self.tool(id) else {
            return;
        };
        let (done, paths, kind) = call.with_untracked(|c| {
            let paths: Vec<PathBuf> = c
                .content
                .iter()
                .filter_map(|content| match content {
                    ToolCallContent::Diff(diff) => Some(diff.path.clone()),
                    _ => None,
                })
                .collect();
            (c.status == ToolCallStatus::Completed, paths, c.kind.clone())
        });
        if !done || paths.is_empty() || self.replaying.get_untracked() {
            return;
        }
        let known = self.asks.with_untracked(|a| {
            a.asked.contains(id)
                || a.unasked.contains_key(id)
                || paths.iter().any(|p| a.reviewed.contains(p))
        });
        if known {
            return;
        }
        let always = self.asks.with_untracked(|a| {
            a.always
                .iter()
                .rev()
                .find(|(k, _)| *k == kind)
                .map(|(_, name)| name.clone())
        });
        let why = match (
            always,
            self.mode
                .get_untracked()
                .map(|id| self.modes.with_untracked(|m| mode_name(m, &id))),
        ) {
            (Some(name), _) => format!(
                "applied without asking: you chose \u{201c}{}\u{201d} earlier",
                clean(&name).replace('\n', " ")
            ),
            (None, Some(mode)) => format!("applied without asking, in {mode} mode"),
            (None, None) => "applied without asking".to_string(),
        };
        self.asks
            .update(|a| drop(a.unasked.insert(id.to_string(), why)));
    }

    /// The tool call with id `id`.
    pub fn tool(&self, id: &str) -> Option<Signal<ToolCall>> {
        self.tools.with_untracked(|tools| tools.get(id).copied())
    }

    /// Add tool call `call` at the end.
    fn push_tool(&self, call: ToolCall) {
        let id = call.tool_call_id.0.clone();
        let call = signal(call);
        self.tools.update(|tools| {
            tools.insert(id, call);
        });
        self.push(Entry::Tool {
            call,
            open: signal(false),
        });
    }

    fn chunk(&self, chunk: ContentChunk, thought: bool) {
        let mut text = chunk_text(&chunk.content);
        let id = chunk.message_id;
        let open = self.entries.with_untracked(|entries| match entries.last() {
            Some(Entry::Agent { message_id, doc }) if !thought && *message_id == id => Some(*doc),
            Some(Entry::Thought {
                message_id, doc, ..
            }) if thought && *message_id == id => Some(*doc),
            _ => None,
        });
        match open {
            Some(doc) => {
                let room = ENTRY_BYTES.saturating_sub(doc.with_untracked(String::len));
                if room == 0 {
                    return;
                }
                if text.len() > room {
                    cut_to(&mut text, room);
                    text.push_str(CUT_NOTE);
                }
                doc.update(|doc| doc.push_str(&text));
            }
            None if text.len() > ENTRY_BYTES => {
                cut_to(&mut text, ENTRY_BYTES);
                text.push_str(CUT_NOTE);
                self.chunk_entry(id, text, thought);
            }
            None => self.chunk_entry(id, text, thought),
        }
    }

    /// A new answer or thought entry, holding `text`.
    fn chunk_entry(&self, id: Option<String>, text: String, thought: bool) {
        if thought {
            self.push(Entry::Thought {
                message_id: id,
                doc: signal(text),
                open: signal(false),
            });
        } else {
            self.push(Entry::Agent {
                message_id: id,
                doc: signal(text),
            });
        }
    }
}

/// `text` cut to at most `bytes`, on a character's boundary.
fn cut_to(text: &mut String, bytes: usize) {
    let mut at = bytes.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
}

/// A title from the agent as a tab shows it: cleaned, on one line, at most
/// [`TITLE_CHARS`] characters.
fn title_of(title: &str) -> String {
    let line = clean(title).replace(['\n', '\t'], " ");
    let line = line.trim();
    if line.chars().count() <= TITLE_CHARS {
        return line.to_string();
    }
    let mut cut: String = line.chars().take(TITLE_CHARS).collect();
    cut.push('…');
    cut
}

/// Whether `mode` is a planning mode: its id or name is "plan".
pub(crate) fn is_plan(mode: &SessionMode) -> bool {
    mode.id.0.eq_ignore_ascii_case("plan") || mode.name.trim().eq_ignore_ascii_case("plan")
}

/// Mode `id`'s name among `modes`, cleaned: its id when it has none.
pub(crate) fn mode_name(modes: &[SessionMode], id: &str) -> String {
    let name = modes
        .iter()
        .find(|m| m.id.0 == id)
        .map(|m| m.name.as_str())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(id);
    clean(name).replace('\n', " ")
}

/// A content block as text for the conversation: text cleaned of control
/// characters; other kinds named.
pub(crate) fn chunk_text(content: &ContentBlock) -> String {
    match content {
        ContentBlock::Text(text) => clean(&text.text),
        ContentBlock::Image(image) => format!("*[an image, {}]*", clean(&image.mime_type)),
        ContentBlock::Audio(audio) => format!("*[audio, {}]*", clean(&audio.mime_type)),
        ContentBlock::ResourceLink(link) => format!("`{}`", clean(&link.uri)),
        ContentBlock::Resource(_) => "*[an embedded resource]*".to_string(),
        other => format!("*[{}]*", clean(other.kind())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_title_is_cut_and_kept_on_one_line() {
        assert_eq!(title_of("Fix\nthe\x1b[2J bug"), "Fix the\u{fffd}[2J bug");
        let long = "x".repeat(500);
        let cut = title_of(&long);
        assert_eq!(cut.chars().count(), TITLE_CHARS + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn a_cut_falls_on_a_character() {
        let mut text = "aé".repeat(10);
        cut_to(&mut text, 2);
        assert_eq!(text, "a");
    }
}
