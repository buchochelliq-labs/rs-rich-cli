# Cornacai

A terminal client for coding agents that speak the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP): Claude Code
through its ACP adapter, Gemini CLI, Codex and the others. Cornacai
(kor-NAH-kai: Portuguese *cornaca*, the elephant's rider and guide, plus
"AI") is the [rs-rich](https://github.com/buchochelliq-labs/rs-rich-cli)
workspace's showcase app for conversations, built on intuiTUIve,
rs-rich-acp and rs-rich-embed.

```sh
cargo install cornacai
cornacai --agent "gemini --experimental-acp"
```

- **Sessions as tabs** on one agent connection (Ctrl+N, Alt+N/Alt+P).
- **Answers stream in as Markdown** and the view follows the end until you
  scroll up; thoughts and tool calls fold into cards with a live status.
- **The prompt** grows as you write, keeps a history, and completes `@`
  file mentions from the workspace; each goes to the agent as a
  `resource_link`.
- **What the agent asks is shown before it happens:** permission prompts
  with one button per option; every write reviewed as a diff, hunk by
  hunk; every command asked about, its environment shown; every read
  shown, and secret-looking ones asked about. Reads and writes are kept
  inside the workspace, and keys typed as a prompt opens do not answer it.
- **Sessions reopen** (Ctrl+O, `--resume ID`) with `session/load` when
  the agent offers it, from a store of the sessions opened.
- **Sign-in** with the agent's own methods when it asks, then the request
  goes again.
- **Turns end when the agent says so:** Esc asks it to cancel, and the
  tab shows a cancel the agent ignores; when the agent exits every tab
  says so, and Ctrl+R restarts it, keeping every conversation and draft
  and sending nothing again.
- **A host program can run one job in it** (the library's
  `first_prompt`, `start_mode` and `on_turn_end`; `--prompt-file FILE`):
  its prompt goes once the session opens, and it learns how each turn
  ended. It cannot answer a permission prompt for you.
- **A shell pane** (Ctrl+T), your own: nothing in it reaches the agent.
  With `--pty`, the agent's commands run on a terminal of their own too.
- **Agents from the marketplace:** `rich plugin install` records an
  `agent` listing's command, and Cornacai offers it.
- **Agent text is untrusted:** control sequences are neutralised, hidden
  characters revealed, and links show where they go.
- **Private:** no network connection of its own, no telemetry, no
  conversation on disk unless you ask for it (`keep_conversations`).

It is a binary first; the small library (`cornacai::{app, Options,
Launch, Handle}`) is described in the guide's
[As a library](https://buchochelliq-labs.github.io/rs-rich-cli/guide/cornacai/#as-a-library).
The user guide is
[Cornacai](https://buchochelliq-labs.github.io/rs-rich-cli/guide/cornacai/)
on the docs site, and the design is
[`docs/design/cornacai.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/cornacai.md).

Written clean-room from the public ACP specification. Inspired by Toad's
public feature list; none of Toad's code is used. MIT.
