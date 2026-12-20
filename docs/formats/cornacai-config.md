# Cornacai's `config.toml`

Cornacai reads its configuration from `cornacai/config.toml` in the user's
config directory: `$XDG_CONFIG_HOME` when it is an absolute path (on every
system), else `~/.config`, and `%APPDATA%` on Windows. A missing file is
the defaults. This page is what the file promises, decided in
[#962](https://github.com/buchochelliq-labs/rs-rich-cli/issues/962) item
14, for the life of Cornacai 1.x.

```toml
agent = ["claude-agent-acp"]
shell = ["bash", "-l"]

[capabilities]
read = true
write = true
terminal = true

[terminal]
pty = false

[sessions]
keep_conversations = false

[turn]
cancel_grace = 10

[look]
theme = "auto"
stylesheet = "cornacai.css"
```

| key | type | default | what it does |
|---|---|---|---|
| `agent` | a list of strings; a string (split on whitespace, with no quoting); or `{ listing = "ID" }` | none: the first start offers the agents found on `PATH`, and saves the choice | the agent: its launch command, or a marketplace listing's id, read again from `agents.json` (`rich plugin install ID`) on each start; a listing that is gone is an error saying how to install it again |
| `shell` | a list of strings, or a string split on whitespace | `$SHELL`, else `sh` | the shell pane's command |
| `capabilities.read` | boolean | `true` | offer `fs/read_text_file`: reads inside the workspace, each shown, secret-looking ones asked about |
| `capabilities.write` | boolean | `true` | offer `fs/write_text_file`: each write reviewed as a diff |
| `capabilities.terminal` | boolean | `true` | offer `terminal/*`: each command asked about |
| `terminal.pty` | boolean | `false` | run the agent's commands on a terminal of their own (pipes when one cannot be opened) |
| `sessions.keep_conversations` | boolean | `false` | keep each conversation and the prompts typed on disk, beside `sessions.jsonl` ([its format](cornacai-sessions.md#kept-conversations)); off, nothing of a conversation is written |
| `turn.cancel_grace` | a number of seconds, more than 0 and at most 3600 | `10` | how long after Esc asks the agent to cancel before Cornacai says it has not stopped |
| `look.theme` | a theme's name: `auto`, `tide-dark`, `tide-light`, `dark`, `light`, `mono`, or one of intuiTUIve's palette themes (`nord`, `gruvbox`, `dracula`, …) | `auto` | the theme. `auto` is `tide-light` when the terminal's background is light, and `tide-dark` otherwise: the terminal is asked for its background colour (`OSC 11`, a fifth of a second at most), then the `COLORFGBG` variable is read, and with neither it is dark |
| `look.stylesheet` | a file's path; a relative one starts at the configuration's directory, `~/` is the home directory | none | a [stylesheet](stylesheet.md) over the theme, read again when it changes |

The command-line flags win over the file: `--agent` and `--` over `agent`,
`--shell` over `shell`, `--no-read`, `--no-write` and `--no-terminal` over
`[capabilities]`, `--pty` over `terminal.pty`, `--keep-conversations` over
`sessions.keep_conversations`, `--theme` over `look.theme`, `--stylesheet`
over `look.stylesheet` (its relative path starts at the current
directory).

## Reading it

- A key Cornacai does not know is ignored, with a warning in the first
  tab. One inside `[capabilities]` gets a louder warning: a misspelt
  `writes = false` would otherwise leave writes on without a word.
- A known key whose value does not read (`read = "no"`, `cancel_grace =
  0`), or a file that is not TOML, is an error: Cornacai does not start,
  and says which key, or which line.
- There is no version key. Keys are only added: none is removed or changes
  meaning before 2.0, so a file written for any 1.x reads in every later
  1.x (a newer key warns in an older one).

## Writing it

Cornacai writes the file only to save the agent: the first time one is
chosen, or given with `--agent` while none is configured. It edits the
TOML where `agent` stands (or adds it at the top), keeping every comment
and the rest of the layout. A marketplace agent is saved as
`agent = { listing = "ID" }`, a built-in or given one as a list. A file
that does not read as TOML is left alone, and the error says what line to
add.

`keys.toml`, beside it, remaps the keys by id: the ids are listed in the
[Cornacai guide](../guide/cornacai.md#keys), and are promised for 1.x.
