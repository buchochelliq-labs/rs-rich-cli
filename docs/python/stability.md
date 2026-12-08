# Stability

What `rs-rich` promises from one release to the next: which names are
stable, how a change reaches you, which Pythons are supported and what the
wheel contains.

## Stable and provisional names

A name is **stable** when every Rust crate it exposes is in rs-rich's stable
set, and **provisional** otherwise. These are provisional; everything else
public is stable:

| Module | Provisional | Why |
|---|---|---|
| `rs_rich.data` | the whole module | rs-rich-data is 0.x |
| `rs_rich.diagram` | the whole module | rs-rich-diagram is 0.x |
| `rs_rich.mermaid` | the whole module, with `Markdown(fences=[MermaidFences])` and the `mermaid` built-in plugin | rs-rich-mermaid is 0.x |
| `rs_rich.tui` | `Server`, `ServerHandle`, `serve`, `XTERM_VERSION`, `DEFAULT_MAX_SESSIONS` | serving to a browser is rs-rich-web, 0.x; the rest of the module (intuiTUIve, terminal panes and web views) is stable |
| `rs_rich.plugins` | `LumisPlugin`, and `highlighter="lumis"` | rs-rich-lumis is 0.x, and only in wheels built with `lumis` |

`tests/test_stability.py` checks this table against `rs_rich._stability.PROVISIONAL`,
the one list in code, and against each module: a provisional module sets
`__stability__ = "provisional"` and says so in the first line of its
docstring. The [API reference](api/index.md) marks each provisional page. No
warning is raised for using a provisional name.

`rs_rich._native` is private: its names are not promised, even though the
type stubs describe it. Import from the public modules.

The command line's "experimental" commands and options
([The command line](cli.md)) are provisional in this sense: the word differs,
the promise is the same.

## What each kind of name promises

- **A stable name** follows SemVer. It is removed or changed incompatibly only
  in a major release, after at least one minor release, and at least six
  months, in which using it raises `DeprecationWarning` naming its
  replacement. Removing or renaming a stable name, changing an exception's
  class or a documented `kind` ([Exceptions](errors.md)), or changing a
  parameter's kind or default, is a major change. Adding a name, a keyword
  argument with a default, or a `kind` value is a minor change.
- **A provisional name** may change or go in a minor release. The change is
  listed in the release notes, and a removed name gets one minor release of
  `DeprecationWarning` where that is cheap, with no promise. When its crate
  reaches 1.0, the name becomes stable in the next minor release.
- **Deprecations** raise `DeprecationWarning` (not `FutureWarning`: the
  audience is developers, and pytest shows it), at the caller's line, and are
  listed in the release notes' Python section. The first one is
  `MicroRegistry(trust_project=...)`, now `project_trusted=`.
- **Versions** are PEP 440, so `rs-rich ~= 1.2` means what Python users
  expect. The Rust crates bundled in a wheel do not set its version: a major
  release of a bundled crate is a major release of the package only if it
  changes what Python sees.
- **The API snapshot is the stubs.** At each release the stubs
  (`_native.pyi`) and every module's `__all__` are compared with the last
  `python-v…` release (`scripts/python_api_diff.py`); a stable name that is
  gone fails a minor release.

## Rich compatibility

`rs_rich` tracks the Rich release named in the repository's `UPSTREAM.toml`
(15.0.0 today), for the Rich modules listed in
[Compatibility](compatibility.md):

- **Names**: every public name of a covered Rich module exists at the same
  `rs_rich` path, with Rich's parameter names, kinds and defaults.
  `tests/test_rich_surface.py` checks this against the real Rich; each
  exception to it is listed, with its reason, in
  `crates/rich-py/rich-surface-allowlist.txt`.
- **Output**: the same as Rich's, byte for byte, except the documented
  differences.
- **What is not covered** is listed as missing, never silently absent.
- **When Rich changes**: a name Rich adds arrives in a minor release. A name
  Rich renames or removes stays in `rs_rich` as a deprecated alias until the
  next major release. Compatibility names the Rich version each minor
  release matches.

## Python versions and platforms

- **CPython 3.11 and later.** Every CPython that is not end of life on a
  release's date is supported. Dropping one that has reached end of life is a
  minor release, announced in the release before it. A new CPython is
  supported from the first minor release after its .0; the abi3 wheel already
  installs on it.
- **Free-threaded CPython** (3.14t) is supported, with a wheel of its own and
  the whole test suite in CI ([Threads](threads.md)).
- **PyPy and GraalPy** are not supported: the abi3 wheel does not cover them.
- **Wheels** for Linux (x86-64 and arm64, glibc and musl), macOS (arm64 and
  x86-64) and Windows (x86-64 and arm64); the sdist everywhere else, which
  builds with Rust 1.90 or later and maturin.

## What the wheel contains

One wheel per platform holds every module above, the `rich-rs` command and
the type stubs, with the package's licence and the third-party notices of
everything compiled into it (`THIRD_PARTY.md` in the wheel's licence files).
There are no extras.

Two features are only in builds from source, and are provisional:
`lumis` (the tree-sitter code highlighter, `maturin build --features lumis`)
and `mmdc` (Mermaid through its own CLI, `--features mmdc`, which runs an
external program).

## Exceptions and threads

[Exceptions](errors.md) lists every exception class, its bases and its `kind`
values, which are part of this promise. [Threads](threads.md) lists what may be
shared between threads.
