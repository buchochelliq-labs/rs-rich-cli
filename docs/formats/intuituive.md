# intuiTUIve's files, ids and environment

What rs-rich-intuituive reads besides stylesheets
([the stylesheet language](stylesheet.md)), decided in
[#958](https://github.com/buchochelliq-labs/rs-rich-cli/issues/958) item 9.
Each is a promise for the life of rs-rich-intuituive 1.x: what is accepted
keeps its meaning, additions come in minors, and what a version does not
know is skipped, not refused, where the format says so.

## Keymap files

`App::keymap_file` reads one; `App::keymap` and `Ctx::set_keymap` take the
same pairs in code.

```toml
# A comment. A [section] line is skipped, so the file may be TOML.
[keys]
editor.save = "ctrl+s f2"
text_area.undo = ctrl+z
app.quit = none
```

- One `id = keys` a line. The keys are rs-rich-interact's key names
  (`ctrl+s`, `f2`, `shift+tab`: its key-name grammar), separated by spaces
  or commas, in double quotes or not. `none` (or nothing) unbinds the id.
- `#` starts a comment; blank lines and `[section]` lines are skipped.
- A key name that does not parse is an error naming the line: the file is
  refused, a toast says why, and the last good map stays.
- An id no binding has is not an error: it is reported (the toast and
  `Ctx::keymap_report`) at the next frame, and the rest applies.

### Built-in ids

Every id a built-in widget or the app itself binds is listed in
`crates/rich-intuituive/tests/golden/keymap_ids.txt`, which
`tests/keymap_ids.rs` keeps in step with the sources: the editing actions
(`text_area.undo`, `text_area.word-left`, … from rs-rich-interact's editor
keymaps), the diff view's (`diff.next`, `diff.accept`, …), the palette's
system commands (`app.theme`, `app.keys`, `app.maximize`,
`app.minimize`, `app.screenshot`, `app.bell`, `app.quit`) and the app's own
actions (`app.quit`, `app.bell`, `app.help`, `app.palette`). An id leaves
only in a major. A built-in binding's default keys may gain a key in a
minor, never lose one.

## Theme files

`Theme::with_config`, `Theme::load` and `App::theme_file` read rich's theme
format: a `[styles]` section of `name = style` lines. intuiTUIve reads
these names, and promises them:

| name | what it styles |
|---|---|
| `border`, `border.focused` | a panel's border, and with the focus |
| `title` | a panel's title |
| `accent`, `muted`, `good`, `warn`, `bad`, `selected` | the built-in widgets' accents, hints, states and selection (`bad` is also an error's) |
| `error`, `border.error` | a node in error, and its panel's border (else `bad`) |
| `button`, `button.primary`, `button.danger`, `button.success`, `button.warning`, `button.focus` | the stock buttons |

Any other name is added for markup (`[accent]…[/]`) and for a
stylesheet's `$name`. `EditorTheme::names()` (`monokai`, `dracula`,
`vscode_dark`, `github_light`) and the palette's theme names are promised
the same way: a name leaves only in a major.

## Queries

`query::parse` reads the filter language a filter box or a command bar
offers; its syntax is in the `query` module's documentation (bare and
quoted words, `field:value`, `field.modifier:value`, comparisons, `+tag`
and `-tag`, `and`, `or`, `not`, `!` and parentheses). What parses keeps
its meaning in 1.x; new modifiers and comparisons come in minors. A query
is at most `query::MAX_QUERY_LEN` (64 KiB) and nests at most
`query::MAX_NESTING` (64) deep; past either, it is an error.

## State files

Written whole and renamed into place (`state::write_atomic`), under the
directory `state::state_dir` names: `$XDG_STATE_HOME/<app>` (else
`~/.local/state/<app>`) on Linux and the BSDs,
`~/Library/Application Support/<app>` on macOS, `%LOCALAPPDATA%\<app>` on
Windows. App and file names are single plain names.

- **Frecency stores** (`state::FrecencyStore`): one visit a line,
  `rank<TAB>last<TAB>key`, `rank` a number, `last` seconds since the Unix
  epoch, `key` the rest of the line. A line that does not read so is
  skipped, so a newer version's lines do not break an older one.
  `files::frecency()` keeps **every app's** directory visits in one shared
  file, `frecency.tsv` in intuiTUIve's own state directory, as zoxide keeps
  one list for every shell; `files::frecency_at` keeps an app's own.
- **Histories** (`complete::history_in`, `complete::history_file`): one
  entry a line, oldest first.

## The log console

`log::install_console` (the `tracing` feature) sends an app's `tracing`
events to `rich console` when `INTUITUIVE_CONSOLE` is set: `1` for the
default socket, or the socket's path. The default socket is
`console/console.sock` in intuiTUIve's state directory (`state_dir`
of `intuituive`). Each event is one JSON line, the record `rich log` reads
(rs-rich-ext's `log_stream::Record`); the inspector's trace has the target
`intuituive::trace`. rs-rich-intuituive and rs-rich-cli keep the path and
the format the same: `the_default_socket_is_intuituives` in
`crates/rich-cli/src/console.rs` fails when they differ.

## Environment

The names and the values listed hold for 1.x. New values may be added in
a minor; a value not listed is ignored.

| variable | read by | values |
|---|---|---|
| `INTUITUIVE_INSPECT` | `App::new` | set and not empty or `0`: the inspector opens |
| `INTUITUIVE_CONSOLE` | `log::install_console` (`tracing`) | `1`: the default socket; a path: that socket; empty or `0`: off |
| `INTUITUIVE_ACCESSIBLE` | the accessible modes | `linear`: linear mode; `0` or `false`: off; anything else: the cursor-tracking mode |
| `RICH_A11Y` | the accessible modes, motion | rs-rich-ext's list; `screen-reader`: the cursor-tracking mode (unless `INTUITUIVE_ACCESSIBLE` says otherwise); `no-animation`, `reduced-motion`: no animation |
| `RICH_ANIMATION` | motion | rs-rich-ext's booleans (`0`/`1`, `false`/`true`, …): animation off or on, over `RICH_A11Y` |
| `RICH_PAINT_STRATEGY` | the painter | as rs-rich-ext reads it |
| `RICH_RECORD_AUDIO` | `audio` | a directory: played sound is also written there for a recorder |
| `RICH_NERD_FONT`, `NERD_FONT` | `files::filetype::nerd_font` | `1`, `true`, `yes`, `on`; `0`, `false`, `no`, `off`: icons on or off; else the fonts are looked for |
| `UPDATE_SNAPSHOTS` | `testing` | set: snapshot assertions write their files |
| `VISUAL`, `EDITOR` | `Ctx::edit_text`, `open::editor` | a program and its arguments |
| `OPENER` | `open::system_opener` | a program and its arguments |
| `TMUX` | the painter | set: no terminal scrolling (tmux redraws a scrolled region itself) |
| `XDG_STATE_HOME`, `HOME`, `LOCALAPPDATA` | `state::state_dir` | the base directories above |
| `XDG_DATA_HOME` | `files::trash`, the font search | the home trash, the fonts |
| `USERPROFILE`, `WINDIR` | `files` (Windows) | the home directory, the system fonts |
