# The command-line contract

What the `rich` command line promises from 0.1.0, and what it does not. The
promise is the command line itself: its commands and flags, its exit codes,
the `--report json` envelope, which stream gets what, and the environment
it reads. It covers the `rich` binary and the Python wheel's
`rs_rich.cli`, which run the same code. rs-rich-cli has no Rust API to
promise ([`__private`](https://docs.rs/rs-rich-cli) is outside SemVer).

Every flag is in the [CLI reference](cli-reference.md); how to use them is
[Using the CLI](cli.md). This page is the maintainer's decisions on #964,
written down.

## What is promised

From 1.0 on, within a major release:

- **Adding** a command, a flag, an alias, a flag's value, an exit class,
  a report field or a `code`/`error.kind` value is a minor release.
- **Renaming** adds the new name and keeps the old one as a deprecated
  alias (below).
- **Removing** a stable flag or command, or changing what an existing flag
  means, needs a major release.
- **Short flags** are never reassigned outside a major release
  ([DIVERGENCES §34](DIVERGENCES.md#34-rich-j-is-json-and-rich-x-is-syntax)'s
  `-j` and `-x` are the precedent).
- **Experimental** commands and flags (below) can change or go in any
  minor release, with a CHANGELOG line.

Not promised:

- `--help`'s text, layout and wording, and the order of its options;
- the wording of messages (scripts read `code` and `exit_code`, not
  `message`);
- rendered output beyond what the [1.0.0 plan](plans/1.0.0.md) promises
  for it;
- the reference's prose.

### A new command can shadow a file

`rich foo` runs the command `foo` when there is one, and renders the file
`./foo` when there is not. A later minor release that adds a `foo` command
changes what `rich foo` does, so **scripts name a file as `./FILE`, or
after `--`**:

```bash
rich ./"$name".md
rich --markdown -- "$file"
```

## Stable and experimental

Stable:

- rich-cli 1.8.1's 41 options (marked `(rich-cli)` in `--help` and the
  reference), with the differences
  [DIVERGENCES](DIVERGENCES.md) records (§34, §51, §52, §53, §56);
- the subcommand spellings of rich-cli's modes: `print`, `markdown`/`md`,
  `rst`, `syntax`/`code`, `json`, `csv`/`tsv`, `ipynb`/`notebook`, `rule`;
- every other command and flag not listed below. Plain `--csv` is rich-cli's
  table byte for byte (the golden tests pin it), and ` ```mermaid ` and
  ` ```dot ` fences in `markdown` have no flag of their own: both are
  stable.

Experimental, marked `(experimental)` at the start of their help in
`--help` and the reference, and with `"experimental": true` in their
report:

| command or flag | built on |
|---|---|
| `rich mermaid` (`mmd`) | rs-rich-mermaid |
| `rich dot` (`graphviz`), `rich deps --graph`, `rich schema --er` | rs-rich-diagram |
| `rich profile`, and its `--report json` document | rs-rich-data |
| `rich schema` with an Arrow schema | rs-rich-data's `arrow` feature |
| `--infer` (on `--csv`) | rs-rich-data |
| `--highlighter lumis` | rs-rich-lumis (the `lumis` feature) |
| `rich serve` | rs-rich-web (the `serve` feature) |

A `.mmd` or `.dot` file found by its extension is experimental the same
way. There is no namespace and no gate: promoting one is this label going.

## Exit codes

| code | class (`code` in the report) | meaning |
|---|---|---|
| 0 | `success` | done. A reader that closes the pipe early (`rich big.md \| head`) is not a failure, as in rich-cli |
| 1 | `cancelled` | the user declined or cancelled: a prompt answered no, Esc, `rich plugin install` declined |
| 2 | `usage` | bad flags or config, a combination that is not supported, a feature not in this build |
| 3 | `input` | cannot read or write: a missing file, the network, a permission, no terminal and no default |
| 4 | `data` | the input was read but is malformed, cannot be rendered, or failed verification (`error.kind` says why) |
| 5 | `gate` | a check ran and found a failure: `--diff --threshold`, `rich deps --audit`/`--policy`/`--baseline`, a `bench compare` regression, a `rich record --check` or `rich plugin verify` mismatch |
| 126, 127 | `command` | `rich spin`: the command cannot be run, or is not found |
| the command's | `command` | `rich capture` and `rich spin`: the command's own status, or 128+N when signal N killed it |
| 130 | `interrupted` | Ctrl+C (SIGINT) |
| 128+N | `interrupted` | `rich serve` stopped by signal N. Other commands are simply killed by SIGTERM, which a shell shows as 143 |

These numbers keep their meanings for 1.x, and a failure never moves to
another class in a minor release. A new class is a minor change only when
no existing failure moves into it. Scripts may rely on 0, on non-zero, and
on the class numbers.

`error.kind` says why within a class. Its values grow only:

| `kind` | class | when |
|---|---|---|
| `verification` | `data` | a marketplace signature, key chain, listing hash or artifact hash does not verify |
| `rollback` | `data` | a marketplace index older than (or reusing the serial of) one already seen |
| `expired` | `data` | a marketplace index past its expiry |
| `mismatch` | `gate` | `rich record --check` screenshots, or `rich plugin verify`'s installed files, differ |

## The report envelope

With `--report json` (or its alias `--machine-json`), every run writes
**exactly one** JSON object to standard error, on every exit, and nothing
else to standard error. `--help` and `--version` are the exceptions: they
print their text and no envelope. Version 1:

```json
{
  "schema_version": 1,
  "ok": false,
  "code": "data",
  "exit_code": 4,
  "command": "plugin install",
  "message": "marketplace index refused: …",
  "error": { "message": "marketplace index refused: …", "kind": "verification" },
  "result": {},
  "notices": [ { "level": "warning", "message": "…" } ],
  "experimental": true
}
```

- **Always present:** `schema_version`, `ok`, `code`, `exit_code`,
  `command` and `result` (`{}` when there is nothing to say).
- **On failure:** `message` and `error.message`, equal (the top-level one
  stays for simple shell consumers). `error.kind` when the command says why.
- **Optional:** `notices`, the run's warnings and notes as
  `{"level": "note" | "warning", "message": …}`, which go to standard error
  as `rich: warning: …` lines without `--report json`; and
  `"experimental": true`.
- `command` is the canonical command path: `"markdown"` for `rich md`,
  `"plugin install"`, `"config show"`, and `""` for the root render
  (`rich FILE`, `rich -m FILE`).

The JSON Schema is
[`schemas/cli/report.schema.json`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/schemas/cli/report.schema.json),
and the contract tests validate every command's envelope against it.

Rules for change:

- adding a field, or a `code` or `kind` value, is a minor change;
- removing or retyping a field needs `schema_version: 2` and a major
  release;
- consumers ignore unknown fields, and treat an unknown `code` by its
  `exit_code`'s class;
- `result`'s shape is per command, and promised only for stable commands.

The envelope escapes DEL, the C1 controls and the bidirectional and
invisible format characters as `\uXXXX`, as it does the C0 controls: the
JSON value is the same, and a terminal showing standard error acts on none
of them. The JSON documents commands write to standard output (below) are
written the same way.

## Streams

- **Standard output carries only the result:** the rendering, the answer
  to a prompt, or the command's JSON document. Everything else goes to
  standard error: diagnostics, warnings, prompts, and the interactive
  commands' screens.
- **The envelope stays on standard error**, so
  `rich --report json x.md > out.txt 2> report.json` keeps the two apart.
- **Commands whose output is a JSON document** write it to standard
  output, as they always have, and the envelope to standard error:
  `rich doctor --report json`, `rich profile --report json`,
  `rich config show/validate/explain`, and `rich plugins list --report json`.
- **`rich plugin`** is the second model: its human output is a report,
  so with `--report json` its data is the envelope's `result`, and
  standard output is empty. So `rich plugins list --report json` (the
  plugins this build has, on standard output) and `rich plugin list
  --report json` (what the marketplace installed, in `result`) differ, and
  both commands' help says so.

### Without a terminal

Colour comes from standard output being a terminal: `--force-terminal`
turns it on into a pipe, and a non-empty `NO_COLOR` or `--no-color` turns
it off. `FORCE_COLOR` is not read
([DIVERGENCES §56](DIVERGENCES.md#56-force_color-is-not-read)). The width
is `--width`, then the terminal's, then `COLUMNS`, then 80; the height is
`LINES`.

With either end redirected, `TERM=dumb`, or a non-empty `CI` other than
`0` or `false`:

- no command waits for keys, and none writes cursor or screen controls;
- the interactive commands fall back as #957 decided: a line prompt on
  standard error and the answer on standard output; with no default, they
  exit 3;
- `rich pager` copies its content to standard output: byte for byte into
  a pipe or a file, and onto a terminal (under `TERM=dumb` or `CI`, or
  with standard input redirected) through the shared sanitizer, styles
  kept and other escape sequences shown rather than run;
- `--pager` does not page.

Why a command fell back is shown as a message; its wording is not part of
the promise.

### Untrusted input

Two choices, written down:

- **Local files and standard input** keep rich-cli's handling of escape
  sequences in the upstream modes: `rich notes.txt` shows what the file
  holds, as rich-cli does. `--sanitize` (or `sanitize = true` in the
  config) is the way out: every resource is shown with its controls made
  visible. URL content, `view`, `log`, `schema`, a text `diff`, labels,
  messages and plugin output are always sanitized.
- **Installed plugins load on every run.** The WebAssembly plugins that
  `rich plugin install` installed and left enabled load on every `rich`
  run, from `RICH_PLUGIN_DIR` or the data directory, each checked against
  the lockfile first; `rich plugin disable` turns one off.

## Flags

- `--opt=value` and `--opt value` are the same, for every long option
  that takes a value, in every command: one shared tokenizer reads the
  command line before any command does. A flag given a value
  (`--pager=yes`) is a usage error.
- Clustered short flags (`-nL`) are refused: `-h` is `--head` and `-v`
  `--version`, as in rich-cli, so help is `--help` only.
- Everything after a bare `--` is a resource or the command's own
  argument, however much it looks like an option. `rich spin` and
  `rich serve` stop reading options at the program they run.
- A configurable boolean has a `--no-…` form. A repeated scalar option
  takes its last value.
- **Deprecation:** a renamed flag keeps its old spelling as an alias that
  warns, `rich: warning: --old is deprecated; use --new (removed in 2.0)`
  (in `notices` with `--report json`), for at least one minor release and
  until the next major. `--help` leaves the old spelling out; the
  reference lists it. Nothing is deprecated today.

## Precedence

Lowest to highest:

1. the built-in default;
2. the environment;
3. the config's `[defaults]`: yours (`~/.config/rich/config.toml`, or
   `--config FILE`), then a project's `./rich.toml` on top;
4. the selected profile (`--profile NAME`);
5. the command line.

`rich config explain` shows each key's chain. The exceptions:

- a project's `rich.toml` cannot turn colour back on against `NO_COLOR`,
  nor name a theme file, exports, `mmdc`, Graphviz, plugins or project
  micro assets, nor set `batch_name_template`, `overwrite = true` or
  `collision = "overwrite"`
  (your own config can);
- the detection variables (`RICH_GRAPHICS`, `RICH_SIXEL`, `RICH_MICRO`,
  …) only refine `auto`: a flag still wins, and no config key sets them;
- the path variables follow flag, then variable, then default
  (`--plugin-dir` > `RICH_PLUGIN_DIR` > the data directory).

## Environment

Every variable the binary reads, by the layer it acts at. The meanings
are `--help`'s Environment section (and the reference's), generated from
the same table; each variable's name, meaning and accepted values hold for
every 1.x unless marked otherwise there.

| variable | layer |
|---|---|
| `NO_COLOR` | environment, below the config (your own config's `no_color = false` beats it) |
| `COLUMNS`, `LINES` | environment: the console's width and height |
| `MANPAGER`, `PAGER` | environment: the pager command |
| `FORCE_COLOR` | not read |
| `RICH_WIDTH`, `RICH_HEIGHT`, `RICH_COLOR`, `RICH_UNICODE`, `RICH_HYPERLINKS` | not read by `rich` |
| `TERM`, `TMUX`, `STY` | detection |
| `RICH_GRAPHICS`, `RICH_SIXEL`, `RICH_KITTY_ANIMATION`, `RICH_KITTY_PLACEHOLDERS`, `RICH_MICRO`, `RICH_CELL_PIXELS` | detection: refines `auto` |
| `RICH_A11Y`, `RICH_ANIMATION`, `RICH_SYNC_OUTPUT`, `RICH_PIXEL_MOUSE` | detection: the interactive commands, `spin`, `banner`, `shell` |
| `TZ`, `TZDIR` | environment: `rich date`'s zone |
| `HOME`, `USERPROFILE`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `LOCALAPPDATA`, `XDG_CACHE_HOME`, `RICH_CACHE_DIR`, `XDG_STATE_HOME` | paths: below their flags |
| `RICH_PLUGIN_DIR`, `RICH_MARKETPLACE`, `RICH_MARKETPLACE_KEYS` | paths and sources: below `--plugin-dir`, `--marketplace`, `--marketplace-keys` |
| `SSL_CERT_FILE`, `SSL_CERT_DIR` | environment: HTTPS trust on Linux |
| `RICH_SHELL_COMMAND`, `PWD` | environment: `rich shell` |
| `FIGLET_FONTDIR` | environment: `rich banner`'s fonts |
| `CARGO` | environment: `rich deps`'s cargo |
| `RICH_RECORD_AUDIO` | set by `rich record` for the program a tape runs |

Not a promise: `RS_RICH_INTERNAL_BATCH_TERMINAL` (set by `--batch` for its
workers), and the variables the test suites set.

## How this is tested

- `crates/rich-cli/tests/contract.rs` runs a representative success and
  failure of the commands with `--report json` and checks the exit code
  and that standard error is exactly one envelope valid against the
  schema;
- a table-driven test covers every row of the exit-code table (on Unix,
  `rich spin -- sh -c 'exit 7'` and the like);
- a unit test checks that the experimental set above is labelled, and this
  page lists it;
- `scripts/smoke_cli.py` runs in CI against the debug binary;
- `scripts/gen_cli_reference.py --check` keeps the reference, the flag
  surface, as the binary describes it.
