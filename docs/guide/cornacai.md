# Cornacai: a terminal client for coding agents

Cornacai (kor-NAH-kai: Portuguese *cornaca*, the elephant's rider and
guide, plus "AI") is a terminal front end for coding agents that speak the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP): Claude Code
through its ACP adapter, Gemini CLI, Codex and the others. You ride and
steer; the agent does the heavy lifting. It is a crate of its own,
[`cornacai`](https://crates.io/crates/cornacai), built on
[intuiTUIve](intuituive/index.md), rs-rich-acp (the protocol) and
rs-rich-embed (the shell pane).

Here it runs against a fake agent that replays a recorded conversation: a
prompt with an `@` file mention, a plan and an answer streaming in, the
agent's edit reviewed as a diff and accepted, a permission prompt for a
command, and the finished turn.

<div class="tape-player" data-cast="../../media/tapes/cornacai/cornacai.cast" data-poster="npt:0:3">
  <img src="../media/tapes/cornacai/cornacai.gif" alt="Cornacai: a prompt with a file mention, a streamed answer with a plan, an edit reviewed as a diff, a permission prompt and the finished turn">
</div>

| An `@` mention | An edit to review | A permission prompt | Done |
|---|---|---|---|
| ![The prompt completing @src/main.rs](../media/tapes/cornacai/mention.png) | ![The agent's edit as a diff, one hunk to accept or reject](../media/tapes/cornacai/review.png) | ![The agent asking to run cargo test in the workspace, its reason in its own words, and its three options explained](../media/tapes/cornacai/permission.png) | ![The finished turn: the answer, the tool cards and the plan](../media/tapes/cornacai/done.png) |

[Tape](../tapes/cornacai.tape) · [Cast](../media/tapes/cornacai/cornacai.cast) · [GIF](../media/tapes/cornacai/cornacai.gif)

More of it, against a scripted agent
([`scripted_agent.py`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/cornacai/tests/agents/scripted_agent.py),
which answers by a keyword in the prompt):

| A new session | Tool calls, the plan, the status bar | The help | At 80 columns |
|---|---|---|---|
| ![An empty session: Cornacai's version, the agent, the workspace, and the first keys to press](../media/tapes/cornacai-session/welcome.png) | ![Nine tool calls, one line each with what came of them, the plan on one line, and the status bar with the context in use and the cost](../media/tapes/cornacai-session/tools.png) | ![The help: every key and what it does](../media/tapes/cornacai-session/help.png) | ![The same session at 80 by 24: the hints row keeps send, help and quit](../media/tapes/cornacai-sizes/tools-80x24.png) |

[Session tape](../tapes/cornacai-session.tape) · [Prompts tape](../tapes/cornacai-prompts.tape) · [Review tape](../tapes/cornacai-review.tape) · [Sizes tape](../tapes/cornacai-sizes.tape)

## Install and start

```sh
cargo install cornacai
cornacai                      # the configured agent, or one found on PATH
cornacai --agent "gemini --experimental-acp"
cornacai -- claude-agent-acp  # the agent's command after --
cornacai --agents             # the agents Cornacai knows, and which are installed
cornacai --sessions           # the sessions kept to reopen
cornacai --resume ID          # reopen one (session/load)
cornacai --prompt-file FILE   # send FILE's text as the first prompt
cornacai --pty                # the agent's commands on a terminal
```

The first time, with no agent configured, Cornacai looks on `PATH` for the
agents it knows, offers the ones it finds, and saves the choice in
`cornacai/config.toml` in your config directory (`$XDG_CONFIG_HOME`, else
`~/.config`; `%APPDATA%` on Windows; see [Files and the
environment](#files-and-the-environment)). An agent given with `--agent` is
saved the same way when none is configured yet. Cornacai never installs an agent: `--agents` says what to
install, and you do it. For Claude, that is the ACP adapter,
`npm install -g @agentclientprotocol/claude-agent-acp` (the command
`claude-agent-acp`); the older `@zed-industries/claude-code-acp`
(`claude-code-acp`) is deprecated, though Cornacai still starts it. On
Windows, npm's `.cmd` launchers are what Cornacai runs.

To build Cornacai from a clone of this repository on Windows, keep the
clone outside a OneDrive folder with Files On-Demand: inside one, the
build failed with "the cloud operation timed out" errors (os error 426
and 389).

If the agent does not answer within 20 seconds, Cornacai says so; and when
it fails to start or to open a session, the notice quotes the error the
agent wrote, which `F2` shows in full.

### Agents from the marketplace

The [plugin marketplace](../marketplace.md) lists agents too, as the `agent`
kind: each listing gives the agent's launch command, the environment
variables it reads, and how to install its program.

```sh
rich plugin search --kind agent
rich plugin install echo-agent    # records its command; installs nothing
```

Installing an agent listing downloads nothing and runs nothing: `rich`
records the listing's verified command in `agents.json` in its plugin
directory, and prints the install hint for you to follow. It shows the listing's
tier, publisher, permissions and launch command first. `cornacai
--agents` and the first-run choice then offer it after the built-in ones,
once its program is on `PATH`, saying where it came from: the listing's
id, its tier, and the environment variables the listing says it reads
(Cornacai sets none of them). An agent picked from the marketplace is saved
by its listing, `agent = { listing = "echo-agent" }`, not by its command:
each start reads it again from `agents.json`, with the checks `rich plugin`
applies, so `rich plugin remove ID` stops Cornacai running it (the error
says how to install it again or give another agent), and a newer version
of the listing takes effect.

The workspace is the current directory (or `--cwd DIR`): the sessions'
working directory, and the root the agent's file reads and writes through
Cornacai are kept inside.

## The screen

- **The tabs,** at the top: one per session, titled by the agent when it
  names the session (24 characters of it), with `…` while a turn runs. The
  mark has its cell whether it shows or not, so the strip does not move
  when a turn starts. When the tabs do not fit, their titles are cut to
  share the row, each ending in `…`.
- **The conversation.** Your prompts, the agent's answers as Markdown,
  streaming in, and its thoughts folded under **Thinking**. Prose is kept
  to about 100 columns, however wide the terminal. The view follows the
  end while the agent writes; scroll up and it stays where you are,
  however the answers above or below it grow, and a line under it counts
  what has arrived since (`↓ 3 new entries below`: messages, tool calls
  and notices, not each streamed word). End, or scrolling back to the
  end, follows again. Each tab keeps its own place, and its cards stay
  folded or open as you left them. Only the entries near the view are
  built, so a long conversation costs a screenful.
- **An empty session** says what it is connected to (Cornacai's version,
  the agent, the mode, the workspace) and the first keys to press, with a
  spinner while the agent starts.
- **Tool calls** are one line each: a verb and what it acts on (`Read
  src/main.rs`, `Run cargo test`), then, at the right, what came of it and
  its status (pending, a spinner while it runs, `✓` or `✗ failed`). What
  came of it is the result, by kind: a read's lines, a search's matches, a
  command's exit status (when the agent reports one), its lines of output
  and how long it took, an edit's size counted from its hunks (`+3 −1`).
  A call still open when its turn ends, is cancelled, or the agent goes
  stops there: `■`, and why. Enter or a click unfolds a card: its command,
  its output (its last 40 lines), its diffs and its terminals' output.
  The line describes what the agent sent; only the status says whether it
  succeeded.
- **The plan,** when the agent has one, above the prompt, on one line:
  how far it is and the step in hand (`Plan 3/5 · Fetch the docs`). F6 or
  a turn running in a terminal of 30 rows or more opens it step by step
  (`✓` done, `▸` under way, `○` to do; eight rows at most); a finished
  plan folds back to its line. Each plan update replaces it whole.
- **The prompt,** which grows to eight rows, then scrolls; its title says
  whether the agent is working, cancelling, has not stopped, or has
  disconnected.
- **The status bar,** under the prompt: the workspace and the session's
  mode, by the name the agent gives it (in the warning style for a mode
  that may stop the agent asking), then the agent's name and version as it
  reports them, the share of its context in use, the tokens (`48k of
  200k`) and the cost so far. The last three are the agent's own
  `usage_update`; an agent that sends none shows none.
- **The hints,** on the last row: the keys that work now. When they do
  not all fit, sending, cancelling, help and quitting keep their place.

A terminal smaller than 50 columns by 12 rows gets a notice instead of a
broken screen. With `NO_COLOR` set to anything but the empty string, or
`--no-color`, Cornacai draws with attributes only (bold, dim, reverse,
underline) and sends no colour sequence.

## Keys

| Key | What it does |
|---|---|
| Enter | Send the prompt; while the agent works, queue it (takes the completion while its list is open) |
| Alt+Enter, Shift+Enter, Ctrl+J | A new line in the prompt |
| Up, Down on the prompt's first or last line | Earlier prompts typed in this workspace |
| `@` | Complete a file or directory of the workspace |
| `/` | Complete one of the agent's commands, with what each does |
| `?` in an empty prompt, F1 | The help: every key that works now |
| Ctrl+A, Ctrl+E | The start, the end of the line |
| Ctrl+K, Ctrl+U | Delete to the line's end, to its start (Ctrl+Y puts it back) |
| Ctrl+W, Alt+D | Delete the word before, after the caret |
| Alt+B, Alt+F, Ctrl+Left, Ctrl+Right | A word back, forward |
| PageUp, PageDown | Scroll the conversation, the prompt keeping the focus |
| Ctrl+Home, Ctrl+End | The start of the conversation; its end, following it again (Alt+L too) |
| Home, End, Ctrl+U, Ctrl+D with nothing typed | The start, the end, half a page up, half a page down |
| Esc | Ask the agent to cancel the running turn (again, if it has not stopped) |
| Ctrl+C | Cancel the running turn; with none running, ask before quitting |
| Alt+Q | Queue the prompt as a follow-up; with none typed, resume a paused queue |
| F5 | The session's queued follow-ups: reorder, remove, edit, resume |
| F6 | Open or fold the plan |
| Shift+Tab | The next of the modes this session uses (its first, plan mode, those picked) |
| Alt+M | Choose any of the session's modes from a list, with what each does |
| Ctrl+N | A new session |
| Ctrl+O | Reopen an earlier session of this agent in this workspace |
| Alt+N, Alt+P, Alt+1 … Alt+9 | The next, the previous, or the numbered session |
| Alt+W | Close the tab (the last one stays; a running turn is asked about) |
| Ctrl+T | Open or close the shell pane (and move into or out of it) |
| Alt+Z | Give the open shell pane the whole screen, and back |
| Alt+=, Alt+- | Widen, narrow the shell pane |
| F2 | The agent's log (what it wrote to its standard error) |
| F3 | The session's activity: its tool calls, by status |
| F4 | Inspect a tool call whole: the one chosen in F3, else the last |
| Ctrl+R | Restart the agent, for every tab; at once when it has disconnected |
| Ctrl+Q | Quit |

A click on a tab opens its session too. The row of hints at the bottom
lists the keys that work now, from the bindings themselves, so it follows
a keys file; so does the help. `cornacai/keys.toml`, beside `config.toml`,
remaps them by id, one `id = "keys"` a line (`none` unbinds), and is read
again when it changes:

```toml
# cornacai/keys.toml
session.new = "ctrl+g"
session.reopen = "ctrl+o"
tab.next = "alt+n"
tab.previous = "alt+p"
tab.close = "alt+w"
shell.toggle = "ctrl+t"
shell.zoom = "alt+z"
shell.widen = "alt+="
shell.narrow = "alt+-"
help.show = "f1"
log.show = "f2"
app.quit = "ctrl+q"
app.interrupt = "ctrl+c"
agent.restart = "ctrl+r"
activity.show = "f3"
prompt.queue = "alt+q"
queue.show = "f5"
plan.toggle = "f6"
tool.inspect = "f4"
transcript.page_up = "pageup"
transcript.page_down = "pagedown"
transcript.half_up = "ctrl+u"
transcript.half_down = "ctrl+d"
transcript.start = "ctrl+home home"
transcript.latest = "ctrl+end end alt+l"
mode.next = "shift+tab"
mode.choose = "alt+m"
turn.cancel = "escape"
```

These ids are promised for 1.x: none is renamed or removed.

Enter, the new-line keys and the editing keys are the prompt's own and
are not remapped there.

## Slash commands

Type `/` and the prompt lists the commands the agent advertised
(`available_commands_update`), each with what it does; typing narrows the
list (a name that starts with what you typed, then one that holds it,
then one that holds its letters in order), Enter takes one. A command is
sent as the prompt's text, as the protocol has it. An agent that
advertises none lists none.

## `@` file mentions

Type `@` and part of a path: the prompt offers the workspace's files that
match, fuzzily, best first (`.git`, `target` and `node_modules` are not
walked). Enter takes one. When the prompt is sent, each `@path` that names
a file or directory inside the workspace goes with it as a
`resource_link` (the file's URI, its name and its size), which every ACP
agent accepts; the agent reads the file itself. The conversation shows
which files went with the prompt.

## What the agent asks

The agent runs with whatever its own process may do: ACP does not sandbox
it, and it can read, write and run anything you can, through its own
tools, without asking Cornacai. Cornacai guards what the agent asks the
*client* to do, shows you the rest, and makes sure your yes means what it
says. The workspace check keeps a confused or misled agent's reads and
writes through Cornacai inside the workspace; it is not a sandbox against
the agent's process.

This is the model, promised for 1.x:

| The agent asks | Refused before Cornacai sees it | What Cornacai does | Default |
|---|---|---|---|
| any `fs/*` or `terminal/*` not offered | yes: "method not found" | the offer comes from `--no-read`, `--no-write`, `--no-terminal` and `[capabilities]` | all three offered |
| `session/request_permission` (the agent then acts itself) | answered *cancelled* when you cancel the turn | always shown; Esc rejects once; a prompt that no longer applies answers *cancelled* | ask |
| `fs/read_text_file` | a path outside the workspace (absolute, links resolved) | answered, and noted in the conversation; a secret-looking file asks first | read, shown |
| `fs/write_text_file` | a path outside the workspace, checked again just before writing | always reviewed as a diff, hunk by hunk; written only on `y` | ask |
| `terminal/create` | a directory outside the workspace | always asked, with the whole command line and its environment | ask |
| a sign-in in the terminal | | the exact command shown first; it runs only once you pick it | ask |

- Every write through Cornacai is reviewed, every command is asked about,
  every permission request is shown, every read is shown.
- Cornacai keeps no allow-list. An "always" option is the agent's to
  remember (usually for the session); Cornacai only labels the changes it
  then makes without asking, and writes nothing of it to disk.
- An auto-approve setting, if one is ever added, will be off by default,
  scoped to one kind of request and the workspace, and never matched on
  the agent's title or option names.

**One prompt for every question.** A permission, a command, a read of a
secret-looking file, a write with nothing accepted, a sign-in, a restart
and quitting all ask the same way: what is asked, then the options as a
list, each with its key and what it does, then the keys, once.

| Key | What it does |
|---|---|
| `y` | Allow once |
| `a` | Allow always (an option of the agent's, where it offers one) |
| `n`, Esc | Deny |
| Up, Down, then Enter | Choose the option under the bar |
| `1` to `9` | The option at that place in the list |

**The safe choice has the focus.** When a prompt opens, the bar is on the
option that grants nothing (the refusal, "not now", "go back"), so Enter
never allows a command, a read or a change by default. An agent that
offers no way to refuse gets one from Cornacai: *Answer nothing*, which
ends the request unanswered.

**Prompts take no typed-ahead keys.** You can type while the agent works,
so a prompt may pop up under your fingers. Every prompt takes no key for
half a second after it opens, nor before it is drawn, nor for half a
second after a prompt that covered it closes: what you were
typing for the prompt editor is dropped, not taken as an answer. Its key
row reads *Keys in a moment* until it takes them. The screen behind a
prompt is dimmed.

**All of it can be read first.** A question taller than the screen (a long
command, a change to many files) scrolls: Page Down, Page Up, Home, End
and the mouse wheel move it, while its warnings, the options and how many
more lines there are (*▼ 23 more lines below*) stay on screen. The options
that allow take no answer until the end was shown; refusing always works.
A question of 4,000 lines or more cannot be shown whole, and can only be
refused.

| A permission prompt | A change to accept or reject | A secret-looking file | A command |
|---|---|---|---|
| ![The agent wants to run a command: where, the command, why in its words, and four options with the refusal in focus](../media/tapes/cornacai-prompts/permission.png) | ![The agent wants to change a file: the diff, and the same list of options](../media/tapes/cornacai-prompts/permission-diff.png) | ![The agent wants to read .env: let it read, or refuse, with refuse in focus](../media/tapes/cornacai-prompts/secret-read.png) | ![The agent wants to run a command through Cornacai: run it, or refuse](../media/tapes/cornacai-prompts/command.png) |

- **Permission prompts.** Every `session/request_permission` opens a
  prompt. It leads with what will happen: for a command, the directory it
  runs in and the command itself, set apart; else in words ("Edit
  src/app.rs: 12 lines added, 3 removed", "Read notes.md", "Fetch URL").
  Then why, in the agent's own words: the last paragraph or two it wrote
  in this turn before the tool call (or, when it wrote nothing, a
  `description` its tool's input carries). Then, dimmed, the technical
  detail: the agent's title for the call and the files (a link's target
  after `→`, and *outside the workspace* for a path that is), and
  whatever else the call's input holds that the prompt does not already
  show, as JSON. A command given as a program and its arguments is shown
  with each argument quoted; one the agent does not spell out is said to
  be so, whatever the call's title. Then the
  agent's options, each with what it means: once (it asks again next
  time), always (it stops asking for this; the agent keeps the choice,
  usually for the session), or refuse.
- **Changes in a permission prompt.** Some agents (Claude's adapter is
  one) apply their edits themselves, after asking; the request then
  carries the change as a diff, which the prompt shows, to be taken or
  left whole, with the same keys: `y` accepts the change (the agent's
  allow-once option), `a` its "allow all edits" option, `n` or Esc
  rejects it. Tab moves to the diff, where the arrows scroll it and `]`
  and `[` step through its hunks. A permission is all or nothing; an edit
  the agent writes through Cornacai (below) is reviewed hunk by hunk. For
  a file in the workspace the diff is made against the file as it is on
  disk, not the agent's copy of it, and says so when the two differ. A
  change to files that control what runs (hooks, editor and agent
  settings) says so beside the options, and names them.
- **Changes made without asking.** In a mode that accepts edits, or once
  you chose an "always" option, the agent asks nothing and its change
  shows only in the conversation. Its card then says so: "applied
  without asking, in Accept edits mode", or "applied without asking: you
  chose “Yes, allow all edits during this session” earlier".
- **Edits.** Every `fs/write_text_file` opens the file's text and the
  agent's as a diff, each hunk a panel of its own with its title in the
  border (`╭─ Hunk 2 · lines 21-22 ─╮`); the hunk under the cursor, the
  first as it opens, has its border in the focus colour. `a` and `r` accept or
  reject the hunk under the cursor, `]` and `[` move between hunks, `A`
  and `R` decide all of them; `y` writes what you accepted (undecided
  hunks keep the old lines), and deciding the last hunk writes nothing by
  itself. The line above the keys says what `y` would do now (`y writes 2
  of 3 hunks`). With nothing accepted, `y` asks instead of refusing
  without a word: write every hunk, go back (in focus), or refuse; with
  every hunk rejected by hand it refuses. `n` or Esc refuses the write.
  The title's size (`+3 −2`) is counted from the hunks. A write refused
  whole is answered with an error, so the agent knows; a partial one is
  written and noted in the conversation (the agent is told the write
  succeeded). Files that control what runs (`.git/`, editor and agent
  settings, MCP configuration) are flagged, and a path through a symbolic
  link shows where the write lands (`→ target`). A file that is not text
  (not UTF-8) is not written, and the notice says why. A write of more
  than 4 MiB is shown as its size and lines added and removed, to accept
  or reject whole.

  | The review opens on a hunk | Accepted, rejected, undecided | Nothing accepted |
  |---|---|---|
  | ![The review of an edit: three hunks headed as panels, the first under the cursor](../media/tapes/cornacai-review/open.png) | ![Hunk 1 accepted, hunk 2 rejected, and what y will write](../media/tapes/cornacai-review/partial.png) | ![y with nothing accepted asks: write every hunk, go back, or refuse](../media/tapes/cornacai-review/nothing-accepted.png) |

- **What a diff could hide.** A line cut at the diff's edge ends in `›`,
  and Left and Right (`h`, `l`) move the lines sideways. Characters that
  hide or reorder text (bidirectional controls, zero-width and other
  invisible format characters, tags) and control characters show as
  their code point, `<U+202E>`, in every diff: a review, a permission
  prompt, a tool card, F4.
- **Commands.** Every `terminal/create` asks first, with the command line
  as a shell would need it typed (`rm 'a b'` is one argument, `rm a b`
  two), every environment variable the agent sets with its value, a
  warning for those that change which program runs or what it does
  (`PATH`, `LD_*`, `DYLD_*`, `GIT_*`, `BASH_ENV`, `ENV`, `NODE_OPTIONS`,
  `PYTHON*`, `PERL5*`, `RUBYOPT`, …), a note when the program is given
  by a relative path (a file in the directory it runs in, perhaps one the
  agent wrote), its directory, and how much of its output is kept. An
  allowed command runs in the workspace, on pipes by default, with no
  controlling terminal: a command that asks for a password on the
  terminal (`sudo`, `ssh`, a Git credential prompt) fails instead of
  drawing over Cornacai and reading your next keys. Its output, as the
  agent reads it, shows in its card. With `--pty` (or `pty = true` under
  `[terminal]` in the config) each command runs on a terminal of its own
  (120 x 40), so programs that look for one colour their output and draw
  their progress; what they write is read as the terminal shows it, as
  plain text (colour and cursor movement dropped, a progress bar at its
  last state). A command whose terminal cannot be opened runs on pipes
  instead.
- **Reads** inside the workspace are answered, and each shows in the
  conversation (*Read through Cornacai: src/main.rs (3.1 KiB), …*). A
  file whose name usually holds secrets (`.env` and `.env.*`, `.netrc`,
  anything under `.ssh`, `.aws` or `.gnupg`, `*.pem`, `*.key`, `id_*`)
  is read only if you say so. A path outside the workspace is refused,
  whatever the agent says. When the workspace is your home directory or
  the root of the file system, the first tab warns you at the start.

`--no-read`, `--no-write` and `--no-terminal` (or `[capabilities]` in the
config) stop offering a capability at all: the agent is then refused before
Cornacai sees the request.

Everything the agent says is untrusted: control characters in its text and
in command output are neutralised, so it cannot move the cursor or retitle
the terminal, and characters that hide or reorder text are shown as
`<U+202E>` in titles, paths, commands, options and diffs. A link in its
answer shows where it goes: `[the docs](https://…)` reads *the docs
(https://…)*, and only `http`, `https` and `mailto` links stay links a
terminal opens; any other (`file:`, an app's own scheme) is plain text.

## Modes

Agents that have modes (Claude's adapter: Manual, Accept edits, Plan,
Auto, Bypass permissions) say which ones when a session opens. The
prompt's title names the current one. Shift+Tab steps through the mode the
session started in, plan mode, and the modes you have picked yourself this
run; any other mode (one that may stop the agent asking, such as Bypass
permissions) is reached with Alt+M, which lists every mode with what it
does, to pick one. A mode other than the starting one and plan mode shows
in the title in the warning style. Cornacai asks the
agent (`session/set_mode`) and shows the new mode once it agrees; if it
refuses, a notice says why and the mode stays. The agent can change the
mode itself, too, and the title follows.

When the agent offers a plan mode, the title names it
(`Shift+Tab, Alt+M · Plan mode too`), and the hints row lists the two keys. In plan mode the
agent works out a plan and changes nothing; when it is ready it asks to
leave plan mode, and that prompt shows the plan, as Markdown, with the
agent's options (to start in which mode, or to keep planning).

## The shell pane

Ctrl+T opens a shell beside the conversation: your `$SHELL` (or `--shell
CMD`, or `shell` in the config, else `sh`) on a real terminal, started in
the workspace with Cornacai's environment, which lives as long as Cornacai
does, so `cd` and environment changes stick. It takes half the width;
Alt+= and Alt+- widen and narrow it (20% to 80%), and Alt+Z gives it the
whole screen, and back. While it has the focus every key goes to the
shell except Ctrl+T (back to the prompt), Ctrl+Q, Alt+N, Alt+P, Alt+Z,
Alt+=, Alt+- and F1. Promised for 1.x:

- it runs your shell, on a terminal of its own (rs-rich-embed's), in the
  workspace, with Cornacai's environment;
- its output is drawn from the terminal emulator's cells, so no byte of
  it reaches your real terminal raw (what a program in it may do with the
  clipboard or the title is rs-rich-embed's to define);
- nothing typed there or printed by it reaches the agent.

## Sessions

Ctrl+N opens another session on the same agent connection; each has its
own conversation, plan, prompt and history, and its tab. All tabs share
one agent process: a restart (Ctrl+R) restarts it for every tab. Tabs are
not limited in number. Alt+W closes the one in front (never the last);
its session stays the agent's, and can be reopened. A permission prompt
or an edit from a session in the background still opens at once, naming
its tab.

### Reopening a session

Cornacai keeps the sessions it opens in `cornacai/sessions.jsonl` in your
state directory (`$XDG_STATE_HOME`, else `~/.local/state`; `%LOCALAPPDATA%`
on Windows): each one's id, the agent's command, the workspace, its title
and when it was last used; the 200 most recent. **The title is the
agent's, or else the first line of your first prompt in it (60
characters at most)**: that much of what you typed is on disk. The
conversation itself is the agent's to keep. The file is readable by you
alone (on Unix, `0600` in a `0700` directory, checked on each write), and
two Cornacai processes share it safely: each change takes a lock. An id
longer than 1 KiB, or holding a control or invisible character, is not
kept. The format is written down in
[`docs/formats/cornacai-sessions.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/formats/cornacai-sessions.md),
and every 1.x reads it.

When the agent offers `session/load` (its `loadSession` capability),
Ctrl+O lists the sessions of this agent in this workspace, newest first,
and the one you pick opens in a tab of its own (or its tab, if it is open
already): the agent replays the conversation into it, and you go on from
there. `cornacai --resume ID` starts with one, and `cornacai --sessions`
lists them all. An agent without `session/load` says so, and `--resume`
opens a new session instead.

**Keeping conversations (off by default).** With `keep_conversations =
true` under `[sessions]` in the config, or `--keep-conversations`,
Cornacai keeps each session's conversation (your prompts, the agent's
answers and thoughts, and each tool call's line; the last 4 MiB of it) in
`cornacai/conversations/` beside `sessions.jsonl`, and the prompts typed
in each workspace in `cornacai/history/`, both readable by you alone.
Ctrl+O then reopens a session even when the agent cannot replay it: its
conversation is shown from Cornacai's own record, over a new session,
and says so (the agent does not remember it). The prompt's history then
outlasts the run. Without the setting nothing of a conversation is
written, and the history lasts while Cornacai runs.

## Follow-ups

While the agent works, Enter queues what you typed as a follow-up of this
session, shown above the prompt, and you can write the next. **Alt+Q**
queues too, at any time: with nothing running or queued, it just sends.

Queued prompts go to the session they were queued in, whichever tab is
in front, one at a time: the next goes only when the turn before it has
ended normally (`end_turn`). Their `@` files are named when you queue
them; the agent reads them when it gets the prompt.

The queue **pauses**, and says why, after a turn that was cancelled,
failed, ended any other way, or may not have reached the agent, and when
the agent disconnects or restarts. Nothing more is sent until you resume
it (Alt+Q with nothing typed, or `r` in F5). A restart keeps the queue.

**F5** lists the session's queue: `K`/`J` move a prompt up or down, `d`
removes it, `e` takes it back into the prompt to edit (Alt+Q queues it
again, last), `r` resumes. The queue lasts while Cornacai runs; it is
not kept for the next start.

## Activity and tool output

**F3** lists the session's tool calls as they are now, with their status
and summary, and counts them by filter: `1` all, `2` running (pending or
under way), `3` failed, `4` asking you (a permission prompt is open for
it); Tab cycles. It opens no card and moves nothing. Enter goes to the
one picked: it is marked `▶` and brought to the top of the conversation,
and stays marked as it updates. `i` inspects it.

**F4** shows a tool call whole (the one marked, else the last): its
arguments as the agent sent them, its output whole (not the card's last
40 lines), every hunk of each diff, its terminals' output, and its raw
output. Each part says how much of it is there: an output is all the
agent sent (an agent may shorten one itself, and the protocol does not
say when); a terminal that dropped its start for its byte limit says
that no fuller output exists. Only the rows in view are built.

## When a turn will not stop, or the agent goes

A turn ends only when the agent says it has, so the prompt's title says
where it is, and nothing claims a turn is over before the agent does:

- **Esc** sends the agent `session/cancel`, and the title reads
  *cancelling…* until the agent ends the turn. If the cancel cannot be
  sent (the agent stopped reading), the tab says so, and the turn goes
  on.
- **After the grace period** (10 seconds; `[turn] cancel_grace` in the
  configuration), a turn still open reads *the agent has not stopped*,
  and the tab says what you can do: wait, press Esc to ask again, or
  restart the agent. The turn stays open meanwhile, and no other prompt
  is sent in that session: Enter keeps your draft and says why. A long
  turn that was never cancelled is never cut short.
- **When the agent exits or closes its connection,** every tab says so,
  with how it ended (its exit code) and its last words on standard error.
  A turn that was running is marked interrupted: what it finished is not
  known, and Cornacai does not send it again. Prompts still open for it
  (a permission, a write to review, a command) say they no longer ask
  anything; what you choose in them is not sent, and a write under review
  is not written. Commands it started are ended.
- **Ctrl+R restarts the agent.** It is one process for every tab, so
  while it is connected Cornacai asks first, listing the tabs and which
  turns would be interrupted; once it has gone, Ctrl+R starts it again
  at once. Your conversations and drafts stay as they are. An agent that
  offers `session/load` reopens each tab's session (what it replays is
  not shown again, as the tab holds the conversation); one that does not
  gives each tab a new session, and the tab says the agent will not
  remember the conversation above it. Nothing is resent: the prompt you
  were writing is still yours to send.

Answers that arrive late from an agent that was replaced (an update, a
turn's end, a request) reach no tab. Starting, signing in, opening and
reopening a session, and changing a mode wait two minutes for the agent;
a prompt waits as long as it takes.

## Signing in

Some agents need you to sign in before they open a session or answer.
When one answers "authentication required", Cornacai shows the sign-in
methods the agent offered when it started, one button each; the one you
pick is sent to the agent (`authenticate`), which does the signing in its
own way (a browser page, an API key it reads), and what failed is sent
again: the session opens, or your prompt goes through. Esc signs in with
none.

A method marked *in this terminal* is one the agent asks the client to
run: the prompt shows the exact command it runs (as a shell would need it
typed), and once you pick it Cornacai gives the terminal to the agent's
own command with that method's arguments (for the Claude adapter, `claude-agent-acp --cli auth
login --claudeai` for a Claude subscription, or `--console` for the
Anthropic Console), you sign in there, and Cornacai comes back and sends
what failed again. Agents offer these methods only to a client that says
it runs them, which Cornacai does when it starts the agent itself.

An agent that wants a sign-in and offers no method Cornacai can use gets
a notice listing what it offered, then two steps: how to sign in by hand,
and Ctrl+N to open a session. For Claude's adapter the first step is the
command to paste into another terminal, built from the one Cornacai
started it with:

```text
claude-agent-acp --cli auth login --claudeai   # a Claude subscription
claude-agent-acp --cli auth login --console    # an Anthropic Console account
```

(or set `ANTHROPIC_API_KEY` before starting Cornacai). For Gemini and
Codex it names their own sign-in and API-key variable.

## Configuration

```toml
# cornacai/config.toml
agent = ["claude-agent-acp"]  # or a string, split on spaces;
                              # or { listing = "ID" }, a marketplace agent
shell = ["bash", "-l"]

[capabilities]
read = true       # answer reads inside the workspace
write = true      # review each write as a diff
terminal = true   # ask about each command

[terminal]
pty = true        # the agent's commands on a terminal (default: pipes)

[turn]
cancel_grace = 10 # seconds after Esc before "the agent has not stopped"

[look]
theme = "auto"              # or tide-dark, tide-light, nord, …
stylesheet = "cornacai.css" # a stylesheet over the theme
```

### The look

Cornacai draws in intuiTUIve's [design language](intuituive/design.md):
no colour is written in its code, so a theme changes all of it.
`look.theme` (or `--theme NAME`) names one: `tide-dark`, `tide-light`,
the 16-colour `dark`, `light` and `mono`, or a palette theme (`nord`,
`gruvbox`, `dracula`, `tokyo-night`, …). `auto`, the default, is
`tide-light` when the terminal's background is light, and `tide-dark`
otherwise: Cornacai asks the terminal for its background colour as it
starts (`OSC 11`, waiting a fifth of a second at most), reads the
`COLORFGBG` variable some terminals set when there is no answer, and
takes the dark theme when neither says.
`look.stylesheet` (or `--stylesheet FILE`) is a
[stylesheet](../formats/stylesheet.md) over the theme, read again when
you save it; a relative path in the file starts at the configuration's
directory.

Every key, its type and its default are written down in
[`docs/formats/cornacai-config.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/formats/cornacai-config.md).
An unknown key is ignored, and the first tab says so; inside
`[capabilities]` the warning is louder, as a misspelt `writes = false`
leaves writes on. A known key whose value does not read stops Cornacai
with an error naming the key and the line. When Cornacai saves the agent,
it edits the file where the key stands, keeping your comments and layout;
a file that is not TOML is left alone, and the error says what to add.

## Files and the environment

| file | where | what |
|---|---|---|
| `config.toml` | `cornacai/` in `$XDG_CONFIG_HOME` when absolute, else `~/.config`; `%APPDATA%` on Windows | the configuration; written only to save the agent |
| `keys.toml` | beside `config.toml` | key remapping, read only |
| `sessions.jsonl` | `cornacai/` in `$XDG_STATE_HOME` when absolute, else `~/.local/state`; `%LOCALAPPDATA%` on Windows | the sessions kept to reopen |
| `agents.json` | rs-rich's plugin directory (`RICH_PLUGIN_DIR`, else the marketplace's own) | the marketplace's agents, read only |

A relative `XDG_*` value is ignored, as the XDG specification says. On
Windows, a file Cornacai once kept under `HOME` (as Git Bash sets it) is
copied to its new place the first time, and the first tab says so.

The environment variables Cornacai reads: `XDG_CONFIG_HOME`,
`XDG_STATE_HOME`, `HOME`, `APPDATA`, `LOCALAPPDATA`, `SHELL` (the shell
pane), `PATH` and `PATHEXT` (finding the agent), and `RICH_PLUGIN_DIR`.
`CORNACAI_FAKE_AGENT` is read only by a test build (the `__fake-agent`
feature, which `--version` names).

## What runs

The agent is its launch command (configured, given with `--agent` or after
`--`, or a marketplace listing's), with nothing added: its program found
on `PATH` (with `PATHEXT` on Windows), started in the workspace with
Cornacai's whole environment (agents need their API keys). Its standard
input and output carry ACP, and its standard error goes to the agent log
(F2, the last 500 lines, in memory). It starts with no controlling
terminal: on Unix in a session of its own, so neither it nor anything it
runs can open `/dev/tty`, draw over Cornacai or read your keys; on Windows
with no console window. Its commands on pipes start the same way.

The agent also reads its own settings, and many agents read them from the
workspace too: `.claude/`, `.codex/`, `.gemini/`, `.mcp.json`, `AGENTS.md`
and the like can name hooks, servers to start, or permissions already
given. Cornacai does not see what the agent loads. In a repository you have
just cloned and do not trust, look at those files before you start an
agent there; the agent's own documentation says which it reads, and
whether it asks first.

## Privacy

Promised for 1.x:

- Cornacai opens no network connection of its own: the agent talks to its
  provider, and Cornacai only to the agent, over its standard streams.
- It sends no telemetry.
- It writes no conversation to disk unless you ask it to: the
  conversations, the prompt's history, the agent log and the queued
  follow-ups live in memory, and go when Cornacai quits. On disk are
  `config.toml` (when it saves the agent) and `sessions.jsonl` (ids,
  titles, workspaces; see above). Keeping conversations is opt-in
  (`keep_conversations`, [above](#reopening-a-session)).

What you send the agent, and what it reads, goes to the agent and from it
to its provider, under the agent's own terms.

## Limits

What an agent can make Cornacai keep is bounded; the values may change in
a minor release.

| what | bound |
|---|---|
| an answer's or a thought's text | 8 MiB, then cut, with a note |
| a tab's title from the agent | 120 characters |
| updates for a session not open yet | 1,000 or 4 MiB, then dropped, with a log line |
| a command's output | 16 MiB, whatever the agent asks for |
| commands at once | 32 |
| the agent's requests at once (prompts open among them) | 64 |
| a message from the agent | 16 MiB; a longer one is dropped, with a log line |
| a write reviewed line by line | 4 MiB of old or new text; a larger one is taken or left whole |
| the agent log | 500 lines |
| sessions kept | 200 |

## As a library

Cornacai is a binary first: the library is the small part a program uses
to run it inside its own intuiTUIve setup, or against a recorded agent:
`cornacai::{app, Options, Launch, Handle}`, and `TurnEnd`, `Ended` and
`Next` for a host program (below). `app(Options)` returns the
intuiTUIve `App` (run it with `.run()`, or drive it) and a `Handle`.
`Launch::command(argv)` starts an agent; `Launch::replay(transcript,
timeout)` has rs-rich-acp's fake agent play a recorded transcript, which is
how the crate's tests drive it on intuiTUIve's `Driver` (no agent, no
network) and how the tape above runs (the binary's test-only
`__fake-agent` feature reads the transcripts named by
`CORNACAI_FAKE_AGENT`, a list as `PATH` is: the first is the agent, each
next one a restart's, as `Options::then_replay` gives them). A
transcript's `{"close": "output"}` step is the agent exiting.

```rust
use std::time::Duration;
use cornacai::{Launch, Options, app};
use rich_acp::replay::Transcript;

let transcript = Transcript::read("conversation.jsonl")?;
let launch = Launch::replay(transcript, Some(Duration::from_secs(10)));
let options = Options::new(launch, "/path/to/workspace").terminals(false);
let (app, _handle) = app(options);
let mut driver = app.driver(100, 30);
driver.settle();
```

`Options` is built with by-value setters (`read_files`, `write_files`,
`terminals`, `pty`, `cancel_grace`, `session_file`, `resume`,
`sign_in_command`, `shell_command`, `shell_pane`, and the host's
`first_prompt`, `start_mode` and `on_turn_end`). The rest of the crate is
its own; the API, what it promises, and the public dependencies (intuiTUIve,
rs-rich-acp and rs-rich-embed, whose majors are Cornacai's) are on
[docs.rs](https://docs.rs/cornacai).

### A host program

A program that already knows what it wants from an agent can use Cornacai
as the screen for that one job: a planning tool, say, that hands an
approved brief to a coding agent and then checks the result itself.

Here the example [`plan_host`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/cornacai/examples/plan_host.rs)
hands a plan to a scripted agent. The person reviews each edit. The agent
says the plan is carried out; the host looks for itself, asks for the step
that was left out, and closes the app once its own check passes.

<div class="tape-player" data-cast="../../media/tapes/cornacai-host/cornacai-host.cast" data-poster="npt:0:6">
  <img src="../media/tapes/cornacai-host/cornacai-host.gif" alt="A host program's job in Cornacai: its prompt goes by itself, an edit is reviewed and written, the host asks for the README that was left out, that edit is reviewed too, and the host closes the app">
</div>

| The person reviews | The host asks for what is missing | The host's check passes |
|---|---|---|
| ![The agent's edit of src/main.rs as a diff, over a conversation that starts with the host program's prompt](../media/tapes/cornacai-host/review.png) | ![The agent says the plan is carried out; under it, from the host program: I checked, README.md does not have the command](../media/tapes/cornacai-host/follow-up.png) | ![Back at the shell, the host says that README.md has the command](../media/tapes/cornacai-host/done.png) |

[Tape](../tapes/cornacai-host.tape) · [Cast](../media/tapes/cornacai-host/cornacai-host.cast) · [GIF](../media/tapes/cornacai-host/cornacai-host.gif)

The code of such a program, in short:

```rust
use cornacai::{Ended, Launch, Next, Options, app};

let options = Options::new(Launch::command(["claude-agent-acp"]), "/path/to/workspace")
    .start_mode("default")
    .first_prompt("Carry out the plan in PLAN.md.")
    .on_turn_end(|turn| match &turn.ended {
        Ended::Stopped(reason) if reason == "end_turn" && turn.from_host => {
            // The host's own check of the work goes here.
            if turn.last_message.contains("All tests pass") {
                Next::Quit
            } else {
                Next::Prompt("The tests do not pass yet. Go on.".to_string())
            }
        }
        _ => Next::Wait,
    });
let (app, _handle) = app(options);
app.run()?;
```

- **`first_prompt(text)`** is sent once, as soon as the first session is
  open. The conversation shows it under "From the host program:". It goes
  as plain text: an `@` in it names no file. A sign-in first does not lose
  it, nor does a restart (Ctrl+R) before it went; once it has gone, it is
  never sent again. On the command line: `--prompt-file FILE`.
- **`start_mode(id)`** puts the first session in that mode of the agent's
  before anything of the host's goes, whatever mode the agent's own
  settings open it in, and again when a restart reopens it. If the agent
  does not offer the mode or refuses it, the person is told why, and
  neither the first prompt nor a follow-up is sent; Ctrl+R tries again.
  The person can still change the mode after.
- **`on_turn_end(|turn| …)`** runs on the app's thread when a turn ends,
  in any tab. `turn.ended` is `Ended::Stopped(reason)` with the agent's
  stop reason (`end_turn`, `cancelled`, `max_tokens`, …),
  `Ended::Failed(why)` for a prompt that failed or whose sign-in did, or
  `Ended::AgentGone(why)` when the agent exited or was restarted during
  the turn. `turn.last_message` is the agent's last message of the turn,
  as it sent it (untrusted text: make it inert before printing it), and
  `turn.from_host` says whether the prompt was the host's.
- It answers with **`Next`**: `Wait` leaves the person to go on,
  `Prompt(text)` sends a follow-up to the same session, and `Quit` closes
  the app. A follow-up is not sent, and the person is told why, when the
  agent is not connected. Nor is one sent to a tab the person has closed.

The host cannot answer for the person. Permission prompts, write reviews,
command prompts and sign-ins are asked as always, and a turn has not ended
while one is open. With none of these options set, nothing is sent until
the person sends it.

## What is not there yet

- An agent terminal shown live as a terminal in its card: on a PTY its
  output is read as plain text.
- Sending a selection from the shell pane to the agent.
- Switching the model, and listing or closing the agent's own sessions:
  they need protocol support in rs-rich-acp first.
- Checkpoints (undoing an edit), images in prompts and answers, and
  managing MCP servers.
- Copying a code block or an answer, searching the conversation,
  exporting it, and a notification when a turn ends or a prompt waits.

The design, its security model and its open questions are in
[the design note](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/cornacai.md).
Cornacai is written clean-room from the public ACP specification; it is
inspired by Toad's public feature list, and none of Toad's code is used.
