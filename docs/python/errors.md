# Exceptions

Every exception `rs_rich` defines derives from `rs_rich.errors.RichError`
(an `Exception`), Rich's own classes included, so one `except RichError`
catches any of them:

```python
from rs_rich.diagram import parse_dot
from rs_rich.errors import RichError

try:
    parse_dot("digraph { a -> }")
except RichError as error:
    print(type(error).__name__, error.kind)
```

```text
DotError syntax
```

## The promise

These are part of the API (see [Stability](stability.md)):

- **The classes and their bases** in the table below. Rich's classes keep
  Rich's bases, with `RichError` above them, so `except ConsoleError` works as
  in Rich. Removing a class, or changing its bases, is a major release.
- **`kind`.** An exception that wraps an error the Rust crates distinguish by
  case has a `kind` attribute: a short string naming the case. The values in
  the table are stable within a major release. A minor release may add values,
  so handle one you do not know; `"other"` names a case that is not named yet,
  and a later minor may give it a value of its own. Changing or removing a
  value is a major release. Type checkers see `kind` as `str`.
- **`__cause__`** is only ever a real Python exception you could catch: the
  exception your callback raised (plugins, transforms), or the `OSError`
  (with `errno` and `filename`) behind an I/O failure.
- **`__notes__`.** When the Rust error has causes of its own (its `source()`
  chain), each is added as a note, outermost first. Python prints them under
  the message. The message itself is the top-level error.
- **Messages** are for people and may change in any release; match on the
  class and `kind`, not on the text. The messages of the port's own
  exceptions (every class below that Rich does not have) show terminal
  controls and bidirectional controls in the text they quote as visible
  escapes (`␛`, `\u{009B}`, `\u{202E}`), so printing one cannot move the cursor
  or reorder the line. The raw values stay in the attributes that carry them
  (`DotError.construct`, `MermaidParseError.line`, …). Rich's own classes keep
  Rich's messages.
- **A panic** (`pyo3_runtime.PanicException`, a `BaseException`) is never part
  of the contract: one that a Python argument can cause is a bug. Please
  report it.

## Every class

`crates/rich-py/tests/test_errors.py` checks this table against the compiled
module: the bases of every class, and that each class with a `kind` lists its
values here.

| Exception | Module | Bases | `kind` |
|---|---|---|---|
| `RichError` | `rs_rich.errors` | `Exception` | |
| `ConsoleError` | `rs_rich.errors` | `RichError` | |
| `StyleError` | `rs_rich.errors` | `RichError` | |
| `StyleSyntaxError` | `rs_rich.errors` | `ConsoleError` | |
| `MissingStyle` | `rs_rich.errors` | `StyleError` | |
| `StyleStackError` | `rs_rich.errors` | `ConsoleError` | |
| `NotRenderableError` | `rs_rich.errors` | `ConsoleError` | |
| `MarkupError` | `rs_rich.errors` | `ConsoleError` | |
| `LiveError` | `rs_rich.errors` | `ConsoleError` | |
| `NoAltScreen` | `rs_rich.errors` | `ConsoleError` | |
| `CaptureError` | `rs_rich.console` | `RichError` | |
| `ThemeStackError` | `rs_rich.theme` | `RichError` | |
| `ColorParseError` | `rs_rich.color` | `RichError` | |
| `NoEmoji` | `rs_rich.emoji` | `RichError` | |
| `LayoutError` | `rs_rich.layout` | `RichError` | |
| `NoSplitter` | `rs_rich.layout` | `LayoutError` | |
| `PromptError` | `rs_rich.prompt` | `RichError` | |
| `InvalidResponse` | `rs_rich.prompt` | `PromptError` | |
| `ExtError` | `rs_rich.ext` | `RichError` | |
| `DiagnosticSpanError` | `rs_rich.ext` | `ExtError` | |
| `TransformError` | `rs_rich.ext` | `ExtError` | |
| `PipelineError` | `rs_rich.ext` | `TransformError` | |
| `DataError` | `rs_rich.ext` | `ExtError` | |
| `SelectError` | `rs_rich.ext` | `ExtError` | |
| `PatchParseError` | `rs_rich.ext` | `ExtError` | |
| `TestParseError` | `rs_rich.ext` | `ExtError` | |
| `ConstraintError` | `rs_rich.ext` | `ExtError` | |
| `LiveCoordinatorError` | `rs_rich.ext` | `ExtError` | |
| `RedactPatternError` | `rs_rich.ext` | `ExtError` | |
| `EncodingError` | `rs_rich.ext` | `ExtError` | |
| `TransferCancelled` | `rs_rich.ext` | `ExtError` | |
| `ArtError` | `rs_rich.art` | `RichError` | |
| `ImageArtError` | `rs_rich.art` | `ArtError` | `feature_not_enabled`, `sixel_encode_failed`, `non_terminal_destination`, `sixel_not_supported`, `sixel_too_large`, `invalid_fit_dimensions`, `unsupported_color_options`, `invalid_adjustment`, `too_large`, `graphics_need_color`, `encode_failed`, `picture_too_large`, `other` |
| `ImageDecodeError` | `rs_rich.art` | `ArtError` | |
| `FigletFontError` | `rs_rich.art` | `ArtError` | `bad_signature`, `bad_header`, `truncated`, `too_large`, `other` |
| `ImageDiffError` | `rs_rich.art` | `ArtError` | `size_mismatch`, `too_large`, `invalid_settings`, `other` |
| `MermaidError` | `rs_rich.mermaid` | `RichError` | |
| `MermaidParseError` | `rs_rich.mermaid` | `MermaidError` | `empty`, `unsupported`, `too_large`, `syntax` |
| `MermaidLayoutError` | `rs_rich.mermaid` | `MermaidError` | `too_large` |
| `MmdcError` | `rs_rich.mermaid` | `MermaidError` | `not_found`, `too_large`, `output_too_large`, `timeout`, `failed`, `io` |
| `DiagramError` | `rs_rich.diagram` | `RichError` | |
| `DotError` | `rs_rich.diagram` | `DiagramError` | `syntax`, `unsupported` |
| `DiagramLayoutError` | `rs_rich.diagram` | `DiagramError` | `too_large` |
| `DataSourceError` | `rs_rich.data` | `RichError` | `malformed`, `other` |
| `SchemaError` | `rs_rich.data` | `RichError` | |
| `ConflictError` | `rs_rich.data` | `RichError` | |
| `MicroError` | `rs_rich.micro` | `RichError` | `invalid_name`, `invalid_size`, `invalid_alt`, `invalid_fallback`, `manifest`, `unsupported_schema`, `needs_newer_reader`, `limit`, `unsafe_path`, `image`, `unknown_asset`, `io`, `lockfile`, `other` |
| `InteractError` | `rs_rich.interact` | `RichError` | `unfinished` |
| `Cancelled` | `rs_rich.interact` | `InteractError` | `cancelled` |
| `NotInteractive` | `rs_rich.interact` | `InteractError` | `not_interactive` |
| `PluginError` | `rs_rich.plugins` | `RichError` | `incompatible_api`, `duplicate_plugin`, `conflict`, `invalid_name`, `failed`, `pipeline`, `other` |
| `HighlightError` | `rs_rich.plugins` | `RichError` | |
| `UnknownThemeError` | `rs_rich.plugins` | `HighlightError` | |
| `HighlighterChoiceError` | `rs_rich.plugins` | `RichError`, `ValueError` | |
| `SheetError` | `rs_rich.tui` | `RichError`, `ValueError` | |

`MicroError(kind="io")` and `MmdcError`'s I/O failures carry what the
operating system said; a micro asset's `io` error has the `OSError` as its
`__cause__`.

## What Rich raises instead

`rs_rich` raises Rich's exceptions where Rich does, with Rich's messages. A
few arguments that Rich accepts and then fails on (huge widths, deep nesting)
raise `ValueError`, `MemoryError` or `RecursionError` up front instead
([Compatibility](compatibility.md#known-differences)).
