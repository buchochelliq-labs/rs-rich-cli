# Contributing

Thanks for helping build the Rust `rich` port! The golden rule of this project is
in **[AGENTS.md](AGENTS.md)** — please read it first. The short version:

- **`crates/rich` is a faithful mirror of upstream.** Match upstream behavior
  exactly.
- **Our own renderers and library features go in `crates/rich-ext`** (or
  `crates/rich-art`), never in core. Documented `rs-rich-cli` binary-boundary
  conveniences may live in `crates/rich-cli` when they only compose public APIs.
- The dependency arrow is one-way: `rich-cli → rich-ext → rich` and
  `rich-cli → rich-art → rich`, with `rich-ext → rich-plugin-api → rich` and
  `rich-ext → rich-macros` behind ext's optional `macros` feature, and
  `rich-cli → rich-mermaid → rich-plugin-api`, and `rich-lumis → rich-plugin-api`, and `rich-cli → rich-record → rich-ext`, and `rich-interact → rich-ext`, and `rich-micro → rich-ext`, and `rich-mermaid → rich-diagram → rich`, and `rich-cli → rich-data → rich-ext`, and `rich-ratatui → rich` (with `rich-interact` behind its `interact` feature), and `rich-intuituive → rich-interact → rich-ext`, and `rich-web → rich-intuituive`, and `rich-embed → rich-intuituive`, `rich-record`.
  Core depends on none of them.
- Each crate (`rs-rich`, `rs-rich-plugin-api`, `rs-rich-macros`, `rs-rich-ext`,
  `rs-rich-art`, `rs-rich-mermaid`, `rs-rich-lumis`, `rs-rich-record`, `rs-rich-interact`, `rs-rich-micro`, `rs-rich-diagram`, `rs-rich-data`, `rs-rich-ratatui`, `rs-rich-intuituive`, `rs-rich-web`, `rs-rich-embed`, `rs-rich-cli`) has its **own independent SemVer**, bumped
  whenever that crate ships. Which upstream release we track lives in
  `UPSTREAM.toml`, not in a version number — see AGENTS.md → Versioning.

## Common workflows

Both are driven by skills (and documented for humans too):

- **Port a module** → [`.claude/skills/port-module/SKILL.md`](.claude/skills/port-module/SKILL.md)
- **Sync a new upstream release** → [`.claude/skills/sync-upstream/SKILL.md`](.claude/skills/sync-upstream/SKILL.md)
- **Cut a release** → [`.claude/skills/release/SKILL.md`](.claude/skills/release/SKILL.md)

Pick up a `type:port` issue, follow the skill, and open a PR.

## Branching

Read **[docs/BRANCHING.md](docs/BRANCHING.md)**. In one line: cut from fresh
`origin/main`, target `main`, and after merging *verify* the work reached `main`
rather than trusting the badge.

That last part is not paranoia — this repo has lost work this way three times.
CI enforces the base branch, merged branches are deleted automatically, and a
local hook refuses to push to a branch whose PR already merged. Enable it once
per clone:

```bash
git config core.hooksPath .githooks
```

## Parity is the point

New faithful-port behavior needs a **golden test** captured from real `rich`:

```bash
pip install "rich==$(grep -m1 -A2 '\[rich\]' UPSTREAM.toml | grep version | cut -d'"' -f2)"
python scripts/capture_golden.py
```

Then assert byte-equality in `crates/rich/tests/`. Only genuinely-upstream output
goes in golden fixtures — our conveniences get ordinary unit tests.

## API conventions

**Builders are `#[must_use]`.** A builder method takes `self` and returns
`Self` (`Node::text("x").bold()`), so a call whose result is dropped does
nothing: the value was moved in and is gone. Every crate except `crates/rich`
(the mirror keeps upstream's shape) turns on
`clippy::return_self_not_must_use` in its `lib.rs`, so such a method must say
so:

- A type that is only useful once used (a renderable, a widget, a component,
  an `*Options` struct, `Node`, `Graph`) carries `#[must_use = "…"]` on the
  type itself, and every function that returns one warns when it is dropped.
- A setter on any other type carries `#[must_use]` on the method.
- A setter on a `Copy` handle that makes its change through shared state
  (`Transport::tick`, `Timer::max_catch_up`) is `#[must_use]` too, though
  the change is made either way: one rule for every builder. A caller
  that only wants the change writes `let _ = transport.tick(d);`.

**Documentation.** Every public item of a stable crate (the fifteen in
[`api/stable.toml`](api/stable.toml)) is documented, and every public type
is `Debug`: each of their `lib.rs` denies `missing_docs` and
`missing_debug_implementations` (#967). An item that genuinely cannot be
documented on its own takes a group doc on its type (as core's `Box`
glyph fields do) or an item-level
`#[expect(missing_docs, reason = "…")]`; never `allow`, never a module- or
crate-level attribute, and never `#[doc(hidden)]` to dodge the lint.
`doc(hidden)` is for macro support and a crate's own binaries, tests and
fuzz targets, outside SemVer. `python3 scripts/check_docs_policy.py` (run in
CI's `release-tests`) lists every exception and hidden item and fails on one
that [`api/docs-exceptions.toml`](api/docs-exceptions.toml) does not list
with its reason, so a new one shows in the pull request and is reviewed like
an API snapshot change. Rustdoc is the reference for the Rust API; the site
is the reference for guides, the CLI, the Python API and parity, and the two
link each other:

- A README's Rust blocks are compiled as doctests
  (`#[cfg(doctest)] #[doc = include_str!("../README.md")]`). No `ignore`:
  tag a block that is not Rust `text`, `toml` or `sh`. `no_run` only where
  running needs a terminal, a network, a browser or an agent.
- Write examples that run: to a `Console` that captures or records, or a
  `Vec<u8>`, not to the terminal.
- A repository path in rustdoc is a link: a page under `docs/` links its
  page on the site (`https://buchochelliq-labs.github.io/rs-rich-cli/<page>/`);
  any other file links GitHub at the crate's record tag,
  `https://github.com/buchochelliq-labs/rs-rich-cli/blob/<crate>-v<version>/<path>`.
  `python3 scripts/gen_versions.py` moves those links when a version
  changes (`--check` in CI fails while one is stale).
- CI's `docs` job builds each stable crate's rustdoc as docs.rs does: the
  pinned nightly of `api/tools.toml`, `RUSTDOCFLAGS="-D warnings --cfg
  docsrs"` and the features of its `[package.metadata.docs.rs]`
  (`python3 scripts/check_docs_policy.py --doc-args <crate>` prints them),
  with the rustdoc lints of `[workspace.lints.rustdoc]`. A crate with
  features has that table and `#![cfg_attr(docsrs, feature(doc_cfg))]`.

## Before every PR

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs the same three, with the Rust version `python3 scripts/ci_rust.py`
prints; a newer or older clippy can find other things. PRs that change a module should also update its row in
[docs/PORTING.md](docs/PORTING.md) and tick the relevant roadmap issue.

### The changelog entry

A change's changelog entry is a file of its own under `changelog.d/`, not
an edit to `CHANGELOG.md`, so that two open pull requests do not conflict
there. See [changelog.d/README.md](changelog.d/README.md);
`python3 scripts/changelog.py check` is what CI runs.

### The minimum Rust version

Every crate builds on the MSRV, Rust 1.90 (the
[policy](docs/stability.md#msrv)); CI's `msrv` job compiles the workspace
and its tests on exactly that toolchain. You only need it to reproduce a
failure there:

```bash
rustup toolchain install 1.90 --profile minimal
cargo +1.90 check --locked --workspace --all-targets --exclude rs-rich-lumis
```

A new crate inherits the value (`rust-version.workspace = true`);
`python3 scripts/check_msrv.py` fails otherwise. A dependency that needs a
newer Rust waits for an MSRV raise, a minor release with a
`### Minimum Rust` line in the changelog, unless it is only in a 0.x crate on
the policy's allowlist.

### When you change a public API

Every published crate's public API is checked in as a snapshot,
`api/<crate>.txt`, made by `cargo public-api`. CI's `public API and SemVer`
job fails when a crate's API differs from its snapshot, with the diff. If the
change is meant, update the snapshot and commit it, so the review sees the API
change:

```bash
python scripts/public_api.py --install         # prints the commands for the pinned tools
python scripts/public_api.py --bless rs-rich   # or no crate: every one
python scripts/public_api.py --check
```

The same job runs `cargo-semver-checks` against each crate's last release on
crates.io (`python scripts/semver_check.py`). Cargo treats every 0.0.x bump as
breaking, so a 0.0.x crate is checked as if its bump were a minor one: each
breaking change must be listed in `api/semver-breaks.toml` under the version
that ships it, with the reason, and a migration note in the CHANGELOG. Both
tools and the nightly behind the snapshots are pinned in `api/tools.toml`.

The Python package's type stubs are checked against the built wheel with
mypy's `stubtest`, and a typed program (`crates/rich-py/tests/typing_usage.py`)
under `mypy --strict`: `python scripts/check_python_stubs.py`, with `rs_rich`
installed. A new class, function or parameter in the bindings needs its stub
in `_native.pyi`.

### When you change the docs

The docs sites build with [Zensical](https://zensical.org/), pinned in
`requirements-docs.txt`; the docs job builds both strictly and fails on a
broken link:

```bash
pip install -r requirements-docs.txt
zensical build --strict -f mkdocs.yml          # the main site, into site/
zensical build --strict -f mkdocs-python.yml   # the Python site, into site/python/
python scripts/check_site_links.py site        # the raw HTML's URLs too
```

A URL in raw HTML (a `<video>`'s `<source>`, an `<img>` in a `<figure>`, an
`<a>`) is written as a Markdown link's would be, relative to the `.md` file:
Zensical rebases every `href` and `src` in a page from its source file to the
built page. `poster` is the exception, left as written, so it is relative to
the built page's URL.

### What CI runs on a pull request

CI plans each pull request with [iq-ci](https://github.com/buchochelliq-labs/iq-ci):
`iq-ci.yml` maps paths to the jobs, matrix entries and Cargo packages a change
needs, `plan the run (iq-ci)` works out the plan, and `ci-ok` checks each
job's result against it. Pushes to `main`, release gates and any change to
`ci.yml` run everything. When the planner cannot run, the job warns
"iq-ci did not plan this run" and plans a full run, so a trimmed run is
never the price of a broken planner.

iq-ci is private, so CI checks it out with a token from the **iq-ci
GitHub App**. Setting it up (once, by the maintainer):

1. **Install the App on `buchochelliq-labs/iq-ci`**, the repository
   CI reads, with *Contents: read*. An installation on `rs-rich-cli` alone
   does not work: minting the token then fails with `Not Found` for
   `repos/buchochelliq-labs/iq-ci/installation`, and every pull request
   falls back to a full run.
2. **Add its credentials to `rs-rich-cli`**, the repository whose CI mints
   the token: the Actions secrets `TRIM_CI_APP_CLIENT_ID` (the App's client
   ID) and `TRIM_CI_APP_PRIVATE_KEY` (a private key from the App's settings,
   the whole PEM).
3. **Optionally, the same two as Dependabot secrets.** Dependabot's pull
   requests cannot read Actions secrets, so without them they always run in
   full. Pull requests from forks get no secrets and always run in full.

## Deviations

If you must deviate from upstream in core, it goes behind an off-by-default Cargo
feature and is recorded in [docs/DIVERGENCES.md](docs/DIVERGENCES.md). If you're
adding something upstream doesn't have, it belongs in `rich-ext`, not core.
