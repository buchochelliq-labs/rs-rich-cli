# Configuration

Noctiluca reads one TOML file: `noctiluca/config.toml` in your config
directory.

| System | The file |
|---|---|
| Linux and other Unix | `~/.config/noctiluca/config.toml` |
| macOS | `~/Library/Application Support/noctiluca/config.toml` |
| Windows | `%APPDATA%\noctiluca\config.toml` |

An absolute `XDG_CONFIG_HOME` moves it to `$XDG_CONFIG_HOME/noctiluca`
on every system (a relative one is ignored). On macOS and Windows, setting
it when the old folder holds files and the new one does not exist yet
reads the old folder that once and says where to move it.

`--config PATH` reads another file. With no file, Noctiluca uses its
defaults; a file named with `--config` must exist. A file over 1 MiB is
refused.

A TOML syntax error stops Noctiluca with the line. Anything else it does
not understand (an unknown table or key, a value of the wrong kind or an
unknown value) is a warning, never an error, and keeps the default, so an
old config still opens. The first warnings show on the status line when it
starts; `noctiluca keys` prints them all.

**The format is a promise.** Every table, key and value on this page
keeps its meaning in every Noctiluca 1.x; new ones come in minors. A
config written for 0.1 (the crate's
[`tests/formats/config-1.toml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/noctiluca/tests/formats/config-1.toml))
loads with no warning in every 1.x, and so does the sample.

The crate has a documented sample with every table,
[`config.sample.toml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/noctiluca/config.sample.toml).

```toml
[startup]
home = "https://docs.rs"
view = "projection"

[search]
url = "https://html.duckduckgo.com/html/?q={}"

[shortcuts]
gh = "https://github.com/search?q={}"
wiki = { search = "https://en.wikipedia.org/w/index.php?search={}", home = "https://en.wikipedia.org" }

[keys]
preset = "vim"
hints = "f ctrl+g"

[media]
audio = false
images = "auto"

[profile]
# name = "work"

[site."github.com"]
view = "reader"
keyword = "s"

[site."github.com".keys]
n = "scroll.down"
"]" = { role = "link", name = "Next" }
```

The command line wins over the file: `--reader` over `[startup] view`,
`--images` over `[media] images`, `--profile` over `[profile] name`, and
`--audio` turns sound on over SSH even when the file says `false`, and
`--mute` turns it off whatever the file says.

## `[startup]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `home` | string | none: an empty page | The page to open when none is named on the command line, and when the address bar is left empty |
| `view` | `"projection"`, `"reader"`, `"pixels"` or `"raster"` | unset: [the pixel view](media.md#the-pixel-view) where the terminal has Kitty graphics, else the projection | The first view. `pixels` is the pixel view in whatever the terminal draws (real pixels, or block characters with the page's text); `raster` starts the debugging view |
| `history` | boolean | `true` | Keep the pages visited (`history.tsv`) and the tabs open (`session.tsv`) in the data directory. Off, neither file is read or written |
| `restore` | boolean | `true` | With no address given, open the last session's tabs again. Off, every start is one tab |
| `transparent` | boolean | `false` | Where a page sets no background of its own, let the terminal's background show: in the faithful projection (a page with a background keeps it), and in Chrome's pixels, whose transparency Kitty keeps. `--transparent` sets it for one run |

## `[look]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `theme` | `"auto"`, `"tide-dark"`, `"tide-light"`, `"dark"`, `"light"`, `"mono"`, or a palette theme's name (`"nord"`, `"gruvbox"`, `"dracula"`, …) | `"auto"` | The theme of Noctiluca's own rows, dialogs and form widgets, from intuiTUIve's [design language](../intuituive/design.md). `auto` is `tide-light` when the terminal's background is light, `tide-dark` otherwise: the terminal is asked for its background colour (`OSC 11`, a fifth of a second at most), then the `COLORFGBG` variable is read, and with neither it is dark. A page's own colours stay the page's. `--theme NAME` sets it for one run |
| `stylesheet` | string | none | A [stylesheet](../../formats/stylesheet.md) over the theme, read again when it changes. A relative path starts at the config file's directory, `~/` is the home directory. `--stylesheet FILE` names one for a run |

## `[search]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `url` | string with `{}` | `"https://html.duckduckgo.com/html/?q={}"` | The search engine for words the address bar does not read as an address or a keyword. `{}` takes the words, escaped. An address without `{}` is a warning, and the default stays |

## `[shortcuts]`

Keywords, over the built-ins (`rs`, `crates`, `mdn`, `gh`). Each key is a
keyword, and its value is one of:

| Value | Meaning |
|---|---|
| a string with `{}` | A search template. The keyword alone opens the template's site (its scheme and host) |
| a string without `{}` | An address the keyword opens, with or without words |
| `{ search = "…", home = "…" }` | A template and a home of their own. Either may be left out: with no `home`, the template's site; with no `search`, the keyword opens `home` |
| `false` | Removes a built-in keyword |

See [Keywords](keys.md#keywords).

## `[keys]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `preset` | `"vim"` or `"plain"` | `"vim"` | The default key set |
| any action id | string of key names | the preset's | The keys for that action, as alternatives separated by spaces. `"none"` or an empty string unbinds it |

`noctiluca keys` lists the ids. A line with an unknown action or a key
name Noctiluca does not know is a warning, and only that line is skipped
(see [Your own keys](keys.md#your-own-keys)).

## `[media]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `audio` | boolean | `false` | Let pages play sound over SSH too (sound is on by default when Noctiluca runs on your own machine). It plays on the machine Chrome runs on |
| `fps` | integer, 1 to 60 | `30` | The most frames a second a moving picture (a GIF, a video) shows: a ceiling, not a target (the `bandwidth` decides how many your terminal is sent); video never goes above 30 |
| `images` | `"auto"`, `"blocks"` (or `"ansi"`), `"kitty"`, `"sixel"`, `"iterm2"` or `"none"` | `"auto"` | How pictures reach the terminal: `auto` asks the terminal, a named mode is obeyed. See [Images](media.md#how-pictures-reach-your-terminal) |
| `blocks` | `"half"`, `"quadrants"` or `"sextants"` | `"quadrants"` | The block characters [the pixel view](media.md#the-pixel-view) is drawn with where the terminal has no graphics, and the projection's pictures: quadrants unless this is `"half"` (a picture in a line of text is always half blocks). Sextants (two by three pixels a cell) need a terminal or font with Unicode 13's, and are for the pixel view only |
| `bandwidth` | bytes a second, as `"4M"`, `"256K"` or a number | 4M here, 256K over SSH, then what your terminal is measured taking | What moving pictures may send the terminal, shared by those in view. Unset, it starts as the guess and follows the rate your terminal takes output at: lowered to it, and here (not over SSH) raised to it too, up to 32M. Short of it, a picture steps down Kitty, iTerm2, Sixel, then half blocks |

## `[adapt]`

Each [terminal adaptation](adaptations.md#terminal-adaptations) by its name, `true` or `false`:

```toml
[adapt]
collapse-nav = false
text-over-pictures = true
```

Every rule is on by default but `text-over-pictures`, which changes what a page means. `--adapt` and `--no-adapt` override this for one run.

## `[profile]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string: letters, digits, `-` and `_`, up to 64 | none: a temporary profile each run | Keep a browser profile under this name, with its cookies and storage, between runs. See [the browser profile](privacy.md#the-browser-profile) |

## `[agent]`

The control socket for scripts and coding agents, and where `Ctrl+G`
sends. See [Scripts and coding agents](agents.md).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `control` | boolean | `false` | Listen on the control socket, as `--control` does (a named pipe on Windows) |
| `read_only` | boolean | `false` | When listening, refuse every action that changes anything, as `--read-only` does |
| `send` | `"clipboard"`, `"pane"` or `"pane:ID"` | `"clipboard"` | Where `Ctrl+G` sends the element you pick: the clipboard, the pane beside this one, or a pane by its id, through the terminal's API |
| `schemes` | list of scheme names | `[]` | Address schemes the control socket's `open` takes beyond `http`, `https` and `about:` (`["file"]` lets an agent open local files). The address bar is not limited so |

## `[site."…"]`: per-site settings

A `[site."PATTERN"]` table applies to the pages it matches. The pattern is
a host (`github.com`), a wildcard (`*.example.com`: the domain and every
host under it) or an address prefix (`"https://example.com/docs/"`). When
several match, the most specific wins: a prefix, then a host, then a
wildcard, and a longer one over a shorter. Only one table applies to a
page.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `view` | `"projection"` or `"reader"` | the current view | The view a page of this site opens in (`raster` is ignored here) |
| `images` | boolean | `true` | `false` shows no pictures on this site, only alt text |
| `audio` | boolean | sound as the run started | `false` keeps this site's media muted. `true` cannot turn sound on in a run that started without it |
| `fps` | integer, 1 to 60 | the `[media]` cap | A frame cap for this site. Read, but not applied yet: the `[media]` cap applies |
| `width` | integer, 20 to 1000 | the terminal's width | The width in cells Chrome lays this site's pages out at |
| `keyword` | string, one word | none | `KEYWORD WORDS` in the address bar searches this site (`site:HOST WORDS` with your search engine) |
| `keys` | table | none | Keys for this site only. See below |

The settings apply when a new page of the site opens.

### `[site."…".keys]`

Each key is one key name, and its value is what it runs:

| Value | Meaning |
|---|---|
| `"ACTION"` | An action, by its id: `n = "scroll.down"` |
| `{ role = "…", name = "…" }` | The element with this accessible role and name, looked up when the key is pressed. `nth = 2` (counting from 1) picks the second of several with the name. No other key is allowed: no selector, no script |
| a list of those | Each in turn: `x = ["top", { role = "link", name = "Home" }]` |

Roles are the accessibility tree's: `link`, `button`, `textbox`,
`searchbox`, `checkbox`, `switch`, `radio`, `combobox`, `listbox`,
`slider`, `spinbutton`, `tab` and `menuitem`. `Ctrl+K` in Noctiluca
writes these lines for you, keeping the file's comments and layout. See
[Keys on one site](keys.md#keys-on-one-site).

## Other files

Noctiluca keeps its data in its data directory: `~/.local/share/noctiluca`
on Linux, `~/Library/Application Support/noctiluca` on macOS,
`%LOCALAPPDATA%\noctiluca` on Windows. An absolute `XDG_DATA_HOME` moves
it to `$XDG_DATA_HOME/noctiluca` on every system, as above.

- `bookmarks.toml`: your [bookmarks](reading.md#bookmarks), written only
  when you add or remove one.
- `history.tsv` and `session.tsv`: the pages visited and the tabs open,
  unless [`history`](#startup) is off. See
  [what Noctiluca keeps](privacy.md#what-noctiluca-keeps).
- `profiles/NAME/`: a [kept profile](privacy.md#the-browser-profile).

### `bookmarks.toml`

```toml
[[bookmark]]
url = "https://docs.rs/{}"
title = "docs.rs"
keyword = "d"
```

One `[[bookmark]]` per bookmark: its `url`, its `title`, and an optional
`keyword` (typed in the address bar, it opens the bookmark; with `{}` in
the address, the words after it fill it in). An entry with no `url` is
skipped and unknown keys are ignored. The file is at most 4 MiB, and
10,000 bookmarks are kept; Noctiluca refuses a bookmark that would go
past either, and leaves the file as it was. Like the config, the format holds for every
1.x: a file written by 0.1
([`tests/formats/bookmarks-1.toml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/noctiluca/tests/formats/bookmarks-1.toml))
loads in every 1.x.

## Environment

These variables are read, and keep their meaning in every 1.x:

| Variable | What it does |
|---|---|
| `RICH_EMBED_CHROME` | The browser to run, when `--chrome` names none |
| `NOCTILUCA_TRACE` | A file to write timings to (timings only: no address, no page text) |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME` | Where the config and the data directory are, when absolute (above) |
| `HOME`, `APPDATA`, `LOCALAPPDATA` | The bases of the default places |
| `XDG_RUNTIME_DIR` | Where the [control socket](agents.md) is made |
| `TMUX`, `TMUX_PANE`, `ZELLIJ`, `WEZTERM_PANE`, `KITTY_WINDOW_ID`, `TERMINAL_BROWSER_TERMINAL_SOCKET` | The terminal's API, for `--split` and `Ctrl+G` |
| `SSH_CONNECTION`, `SSH_TTY` | Run over SSH: sound off, and pictures in a smaller budget, by default |
| `COLORFGBG` | The terminal's background, for the default colours |
| `COLUMNS`, `LINES` | The first page size, before the terminal answers |

`NOCTILUCA_FAKE_ENGINE` and `NOCTILUCA_MEASURE_PROTOCOL` are for
Noctiluca's own tests and not promised.
