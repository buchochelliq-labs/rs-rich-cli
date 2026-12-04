# rs-rich-macros

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/intuituive/mascot/crates/rs-rich-macros.svg" width="96" align="right" alt="Memo the elephant stamping braces and a tick">

Compile-time checked markup and derive macros for
[`rs-rich`](https://crates.io/crates/rs-rich), the Rust port of Python `rich`.

The macros expand to code that uses
[`rs-rich-ext`](https://crates.io/crates/rs-rich-ext), so a crate using them
depends on it either way. Use them through rs-rich-ext's `macros` feature,
which re-exports them (`rich_ext::richf!`) along with its print macros:

```toml
rs-rich-ext = { version = "0.1", features = ["macros"] }
```

or depend on this crate directly, beside rs-rich-ext, and name them as
`rich_macros::richf!`:

```toml
rs-rich-ext = "0.1"
rs-rich-macros = "0.1"
```

rs-rich-ext may be renamed in `Cargo.toml`: the expansions find it under
the name it has there. rs-rich-ext requires the exact rs-rich-macros version
it was released with.

- `richf!("[bold]{name}[/] has {count:>3} items")` builds a `Text`. Unbalanced or
  unclosed tags, unknown style names and unknown theme keys are compile errors.
  Interpolated values are escaped, so user data is never read as markup.
- `style!("bold red on white")` is a compile-time checked `Style`. Every macro
  takes a trailing comma.
- `theme_key!("repr.number")` is a compile-time checked theme key.
- `markup!("[green]ok[/]")` checks a markup literal and returns it as `&str`.
- `#[derive(RichRecord)]` renders a struct or enum as labelled fields, a panel or a
  table row, with `#[rich(skip, label = "…", style = "…", display, format =
  "…", justify = right, order = N)]` on fields (`style` is a style or a
  theme key) and `#[rich(title = "…", panel,
  table)]` on the type.
- `#[derive(Inspectable)]` records what `rich_ext::inspect` reports on a struct or
  enum (type, doc comments, fields with their types, visibility and values,
  variants), with `#[inspect(skip, nested, with = path)]` on fields and
  `#[inspect(methods)]` on the type; `#[inspect]` on an inherent `impl` block
  records its methods' signatures and doc comments.

The grammar, what each macro expands to and its names are under SemVer; the
expanded code and the wording of diagnostics are not. The crate docs say what
each covers.

Independent SemVer from `0.0.1`; see the repository's `AGENTS.md`.
