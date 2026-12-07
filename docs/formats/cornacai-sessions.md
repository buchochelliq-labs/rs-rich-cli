# Cornacai's `sessions.jsonl`

Cornacai keeps the sessions it opens, to reopen them with `session/load`
(Ctrl+O, `--resume ID`), in `cornacai/sessions.jsonl` in the user's state
directory: `$XDG_STATE_HOME` when it is an absolute path (on every system),
else `~/.local/state`, and `%LOCALAPPDATA%` on Windows. This page is what
the file promises, decided in
[#962](https://github.com/buchochelliq-labs/rs-rich-cli/issues/962) item
16, for the life of Cornacai 1.x.

One JSON object a line, the most recently used first:

```json
{"schema":1,"id":"sess_01HX","agent":"claude-agent-acp","cwd":"/home/me/project","title":"Fix the parser","lastUsed":1765000000}
```

| key | type | what it is |
|---|---|---|
| `schema` | integer | `1`. A line with none is read as schema 1 (Cornacai 0.0.x wrote none) |
| `id` | string | the agent's id for the session: at most 1 KiB, with no control or invisible format character (a session whose id is not so is not kept) |
| `agent` | string | the agent it belongs to: its launch command, as one line (`replay` for a recorded agent) |
| `cwd` | string | the workspace |
| `title` | string | the agent's title for it, else the first line of the user's first prompt in it, cleaned, at most 60 characters; may be empty |
| `lastUsed` | integer | when it was last used, in seconds since the Unix epoch |

- **What is on disk.** Only what reopening needs: no conversation. The
  title is the one piece of what the user typed: the first line of their
  first prompt, until the agent names the session.
- **Compatibility.** A key may be added in a minor; none is removed or
  changes meaning before `schema` 2. When Cornacai rewrites a line it
  keeps the keys it does not know, and it keeps a line of a newer schema
  as it was, so an older Cornacai does not erase what a newer one wrote.
  A line that does not read is dropped on the next rewrite.
- **Writing.** The file is rewritten whole on each change: written beside
  it, then renamed over it. It keeps the 200 most recently used sessions.
  Each change holds an advisory lock on `sessions.jsonl.lock` beside it,
  so two Cornacai processes do not lose each other's change.
- **Permissions.** On Unix the file is `0600` and its directory `0700`,
  checked, and set again, on each write.

`tests/formats/sessions-1.jsonl` in the crate is a file as Cornacai 0.1
writes it; every 1.x reads it.
