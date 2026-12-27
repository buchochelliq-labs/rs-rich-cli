# Stability policy

What this project promises users across releases. The 1.0.0 plan's
stability policy grows here; today the page holds the minimum supported Rust
version.

## Minimum supported Rust version (MSRV) {#msrv}

Decided by the maintainer on 2026-12-06
([#966](https://github.com/buchochelliq-labs/rs-rich-cli/issues/966)).

### The value

The stable set builds on **Rust 1.90** and later. The stable set is the
packages going to 1.0.0 together ([the plan to 1.0.0](plans/1.0.0.md#what-100-covers)):
`rs-rich`, `rs-rich-plugin-api`, `rs-rich-macros`, `rs-rich-ext`,
`rs-rich-cli`, `rs-rich-marketplace`, `rs-rich-art`, `rs-rich-micro`,
`rs-rich-record`, `rs-rich-interact`, `rs-rich-intuituive`, `rs-rich-embed`,
`noctiluca`, `rs-rich-acp`, `cornacai` and the `rs-rich` Python package.

It is one value for the whole set, declared once in the workspace's
`Cargo.toml` (`[workspace.package] rust-version`) and inherited by every
crate. The stable crates depend on each other, so a lower number for one of
them would promise a build that no user of the set could make. The 0.x
crates inherit the same value unless they are on the allowlist below.

1.90 is a real floor, not padding: `rs-rich-micro` turns on `rs-rich-art`'s
Sixel encoder, whose `quantette` dependency needs 1.90. 1.0.0 ships on 1.90.

### The window

The MSRV is at most **the latest stable Rust minus six releases** (about
nine months, on Rust's six-week train). That is a ceiling, not a target: the
MSRV stays lower while nothing needs more, and goes up only for a reason, a
dependency we need or a language or library feature we want.

### Raising it

- A raise is a **minor** release, never a patch one. A patch release never
  changes `rust-version`, so a fix can never break a build that worked.
  In a 0.x crate, a raise is its next `0.y` minor.
- The release's CHANGELOG section says so in a `### Minimum Rust` line that
  names the old value, the new one and the reason. The raised crates'
  release notes say it too.

### The allowlist

0.x crates, and optional features of stable crates that turn on a 0.x
crate, may need more than the stable set, inside the same window. Each one is
written here and in `scripts/check_msrv.py`:

| Crate or feature | Minimum Rust | Why |
|---|---|---|
| `rs-rich-lumis` (0.x) | 1.91 | lumis itself needs 1.91 |
| `rs-rich-cli`'s `lumis` feature | 1.91 | turns on `rs-rich-lumis` |
| `rs-rich` (PyPI)'s `lumis` feature (the `lumis` wheel) | 1.91 | turns on `rs-rich-lumis` |

Cargo cannot declare a minimum per feature, so `rs-rich-cli` and
`rs-rich-py` declare the stable set's value, and the two `lumis` features
are documented here and checked on lumis's value in CI.

lumis 0.17 needs Rust 1.95. It comes in once Rust 1.101 is out, which puts
1.95 inside the window, as a change to `rs-rich-lumis` (and the two `lumis`
features) only; the stable set stays on its own value.

### Lockfiles and the resolver

The workspace uses Cargo's resolver 3, whose default prefers dependency
versions whose `rust-version` the workspace's members support. The promise
is: **the stable set builds on the MSRV with the lockfile in this
repository, and with a lockfile Cargo resolves on that toolchain**
(resolver 3, Cargo 1.84 or later). A dependency that later raises its own
floor is taken in by an MSRV raise, never by a patch release.

A library's lockfile is not published to its users: your build resolves
its own. On an older resolver, Cargo can pick a dependency newer than our
MSRV supports; `rust-version` then makes the error a clear "requires rustc
1.90" one.

`cargo install` ignores the lockfile packaged with `rs-rich-cli` and
resolves again, unless you pass `--locked`. For a build that matches what CI
checked:

```bash
cargo install --locked rs-rich-cli
```

### What CI proves

- **`msrv`** (`ci.yml`) installs exactly the declared toolchain and, with
  `--locked`, checks the workspace with its default features and compiles
  its tests, examples and benches with every feature
  (`cargo test --no-run`). Doctests are compiled and run on it too:
  rustdoc has no stable way to compile edition 2024 doctests without running
  them. The rest of the test suite runs only on the version CI names
  (`scripts/ci_rust.py` prints it). `rs-rich-lumis`, and
  the CLI with every feature, are checked on lumis's value.
- **`scripts/check_msrv.py`** (the `release-tests` job) fails when a crate's
  `rust-version`, `rs-rich-py`'s included, differs from the workspace's,
  other than an allowlisted crate's, or when a doc states an old number.
- **`python.yml`'s `msrv` job** checks `rs-rich-py` on the same value, and
  its `lumis` feature on lumis's.
- There is no `-Z minimal-versions` job: our requirements name majors whose
  earliest versions no user is resolved to.

To reproduce a failure:

```bash
rustup toolchain install 1.90 --profile minimal
cargo +1.90 check --locked --workspace --all-targets --exclude rs-rich-lumis
```

### The Python package

`rs-rich-py` has a workspace of its own, so it cannot inherit the value; it
declares it, and `scripts/check_msrv.py` holds the two equal. The package
ships wheels for the common platforms, so most Python users never compile
it: its MSRV matters to contributors, to builds from a git checkout and to
pip building the sdist on a platform without a wheel. Its minimum CPython
(3.11) and its other promises are the Python package's own
([Stability, for Python](https://buchochelliq-labs.github.io/rs-rich-cli/python/stability/)).
