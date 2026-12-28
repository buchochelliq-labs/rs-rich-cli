# rich's `config.toml`

The `rich` binary (rs-rich-cli) reads its settings from two TOML files and
layers them. This page is what the files promise, decided in
[#963](https://github.com/buchochelliq-labs/rs-rich-cli/issues/963) item 5,
for the life of rs-rich-cli 1.x. Every key, its type, its default and its
flag are in the CLI reference's [configuration keys](../cli-reference.md),
generated from the same table the binary reads (`rich config reference`).

## Where the files are

| file | whose | read |
|---|---|---|
| `~/.config/rich/config.toml` | yours | first. `~` is `HOME`, else `USERPROFILE`, on every platform. When `XDG_CONFIG_HOME` is an absolute path, `$XDG_CONFIG_HOME/rich/config.toml` instead (a relative one is ignored); the first run after it moves reads the old directory once and says so. |
| `./rich.toml` | the project in the working directory | second, on top of yours |

`--config PATH` reads that one file, as yours, instead of both;
`--no-config` reads none. Precedence, lowest first: built-in defaults,
`NO_COLOR`, your file's `[defaults]`, the project's `[defaults]`, the
profile selected with `--profile` (its tables from both files, the
project's on top), then the command line. `rich config explain` shows each
layer.

A project's file may change display settings, but not what would let a
directory act on your behalf. These keys are ignored in it, with a
warning, and yours stay: `theme_file`, `export_html`, `export_svg`,
`batch_name_template`, `overwrite = true`, `collision = "overwrite"`,
`plugins`,
`sanitize = false`, `mermaid_backend = "mmdc"`,
`dot_backend = "graphviz"`, `micro_project = true`, and `no_color = false`
while `NO_COLOR` is set. A `highlighter` or `code_theme` it names that this
`rich` does not have is ignored with a warning too; in your own file it is
an error.

## The schema

```toml
version = 1                 # optional; 1 is the only version so far

[defaults]                  # settings, one key per flag
width = 100
pager = false

[profile.ci]                # or [profiles.ci]: selected with --profile ci
no_color = true

[themes.night]              # style names for --theme night
notice = "bold cyan"
```

`[[defaults.rules]]` and `[[profile.NAME.rules]]` hold style rules, as
`--rules` files do; rules add up across the layers rather than replace.
The golden file `crates/rich-cli/tests/formats/config-1.toml` sets every
key, and a test checks that it loads with no warning.

## Compatibility

- A file that rs-rich-cli 1.0 reads is read by every 1.x. Keys and values
  are only added; none is removed or changes meaning before 2.0.
- A key, table or value this `rich` does not know (one a later 1.x added,
  a typo, a value of the wrong type) is ignored, with one warning per file
  and run naming each, so a file written for a later release still loads.
- `rich config validate` is strict: it exits 2 on the first unknown key or
  invalid value, even in a profile that is not selected.
- `version = 2` or higher is refused whole: "needs a newer rich". A
  version 2 will be used only for what an added key cannot express.
- A file is read up to 1 MiB. A project's `./rich.toml` that cannot be
  read or parsed, or that is too large, is ignored with a warning; your own
  file's errors fail (exit 2).
