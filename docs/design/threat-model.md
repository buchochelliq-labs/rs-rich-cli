# Threat model

**Status:** written for 0.0.24 ([workstream 9](../plans/0.0.24.md#9-a-threat-model-docs)),
read against the code on the 0.0.24 branch, and updated by the 0.1.2
security review. It is the starting point of
the structured security review in
[stage 4 of the plan to 1.0.0](../plans/1.0.0.md#stage-4-hardening-01x),
which works through the [checklist](#the-review-checklist) at the end.
Reporting a vulnerability is covered by
[`SECURITY.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/SECURITY.md).

Most of rs-rich is a rendering library: it turns text into terminal output
and has no more authority than the program that calls it. This page covers
the parts that do more. They run code someone else wrote, take files and
signatures from the network, serve a network, drive a browser or start
other programs:

1. [Plugins](#1-plugins-dylib-and-wasm): native libraries and WASM modules.
2. [The marketplace](#2-the-marketplace-and-its-signer): the signed index,
   the key chain, installs, the lockfile and the signing workflow.
3. [`rich serve` and rs-rich-web](#3-rich-serve-and-rs-rich-web).
4. [Noctiluca and Chrome](#4-noctiluca-and-chrome).
5. [rs-rich-embed's PTY host](#5-rs-rich-embeds-pty-host).
6. [TLS, certificates and redirects](#6-tls-certificates-and-redirects).
7. [ACP agents for Cornacai](#7-acp-agents-for-cornacai).
8. [The log console](#8-the-log-console-rich-console): `rich console`
   and an intuiTUIve app's events on a local socket.

## How to read this page

Each surface has the same parts:

- **Assets:** what an attacker wants.
- **Trust boundaries:** where data or control passes from a less trusted
  party to a more trusted one.
- **Entry points:** where the less trusted side's input arrives.
- **Threats,** in a table. The letter is the
  [STRIDE](https://en.wikipedia.org/wiki/STRIDE_model) category:
  **S**poofing, **T**ampering, **R**epudiation, **I**nformation disclosure,
  **D**enial of service, **E**levation of privilege. Each threat names its
  mitigation, linked to where it is implemented or documented, and its
  state:
  - **verified:** read in the code for this page (not yet checked against
    tests: that is stage 4's work);
  - **documented:** the docs say so, and the code was not read closely
    enough to confirm it;
  - **unverified:** neither could be confirmed;
  - **gap:** no mitigation, or only a partial one;
  - **mitigated:** a gap the 0.0.24 hardening round closed, linked to
    the fix and its test;
  - **planned:** the feature is designed but not built.
- **Gaps:** what the review should decide on: fix, accept or record.

Code links point at `main` and name a file, not a line, so they do not go
stale; the review reads the code at the release candidate.

## Who the attackers are

| Attacker | Can | Cannot (assumed) |
|---|---|---|
| **A plugin author** | Publish a WASM plugin, micro pack or theme to the marketplace; hand someone a native library | Change the signed index without the main key |
| **A marketplace contributor** | Open listing pull requests | Merge without a maintainer, or reach the signing environment's secrets |
| **A network attacker** | Read and change traffic it carries; run a TLS-inspecting proxy with a root the system trusts | Forge a certificate for a host without such a root |
| **A web page** | Run script in Chrome; send any text, title, URL or markup to Noctiluca; open WebSockets to `127.0.0.1` from a victim's browser | Escape Chrome's sandbox (out of scope: Chrome's own bugs) |
| **A program's output** | Write any bytes to a PTY: escape sequences, OSC strings, queries | Write to the user's terminal except through the emulator |
| **A coding agent** | Send any ACP message; run with its own process's permissions | Reach the client's file system or terminals except through what the client offers |
| **Another local user** | Connect to `127.0.0.1` ports; read world-readable files | Read another user's private (mode 700) files, or their process memory |
| **A cloned repository** | Ship a `./rich.toml`, Markdown, DOT, Mermaid or other files the user renders | Choose what the user's own config or command line says |

Out of scope: an attacker who already runs code as the user, owns the
user's account or the maintainer's GitHub account, or holds both
marketplace keys. Bugs in Chrome, the terminal emulator, the operating
system's PTY or the Rust toolchain belong to those projects, though the
review notes where rs-rich makes one easier to reach.

## Cross-cutting mitigations

These apply to more than one surface, and the sections below refer to them.

- **Terminal output from untrusted input is sanitized.** Plugin output,
  page text in Noctiluca, `rich view`, `rich diff`, `rich log` and the
  schema view make every control character visible
  ([`rich_ext::sanitize`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-ext/src/sanitize.rs),
  [`noctiluca::clean`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/noctiluca/src/clean.rs)).
  Upstream's rendering commands (`rich FILE`, `rich URL`, `--markdown` and
  the rest) keep upstream's output, so they pass terminal controls through
  unless `--sanitize` is given (see [section 6](#6-tls-certificates-and-redirects)).
- **A project's config is untrusted.** A `./rich.toml` in the working
  directory may not load plugins, name a theme file, choose files to write,
  have existing files replaced (`overwrite`, `collision = "overwrite"`),
  name a batch's outputs, turn sanitizing off, start a browser (`mermaid_backend = "mmdc"`), run
  Graphviz or trust its own micro assets; each such key is dropped with a
  note
  ([`config.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/config.rs),
  `UNTRUSTED_*`; [PLUGINS](../PLUGINS.md#security-threat-model)). A
  `highlighter` or `code_theme` this build does not have is passed over with
  a warning, so a project cannot stop `rich` with one (0.1.2). **verified**
  (tests).
- **Parsers of outside input are fuzzed** nightly: markup, ANSI, Markdown,
  DOT, Mermaid, CSV, JSON, JSONL, stylesheets, the VT emulator, tapes,
  WebSocket frames and the page's input, the plugin manifest and WASM
  loading, and the marketplace's documents, signatures and artifacts
  ([fuzzing](fuzzing.md)).
- **Network features are opt-in at build time.** `rich serve` is behind
  the CLI's off-by-default `serve` feature, native plugins behind
  `dylib-plugins`, and URL fetching behind `fetch`.

## 1. Plugins: dylib and WASM

Documented in [PLUGINS: Security](../PLUGINS.md#security-threat-model) and
[the plugin-loading design](plugin-loading.md). Code:
[`rich-ext/src/plugin_loading/`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/crates/rich-ext/src/plugin_loading)
and [`rich-plugin-api/src/abi.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-plugin-api/src/abi.rs).

**Assets:** the user's account (files, credentials, network) for a native
plugin; the integrity of what the terminal shows, and the terminal itself,
for every plugin; the `rich` process's availability.

**Trust boundaries:**

- the `rich` process and a native library loaded into it (none in
  practice: the library runs as the process);
- the host and a WASM instance (the wasmi interpreter);
- a plugin's output and the user's terminal.

**Entry points:** `--plugin PATH`; `plugins = [...]` in the user's config or
a `--config` file; packages installed with `rich plugin install`; the
manifest a module returns; every call's output (text, highlighter spans,
fence output, markup).

| | Threat | Mitigation | State |
|---|---|---|---|
| E | A cloned repository's `./rich.toml` loads its own plugin | `plugins` in a working-directory config is ignored with a note ([`config.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/config.rs), `UNTRUSTED_PLUGINS`) | verified |
| E | A native library runs arbitrary code in `rich` | Trust-only by design. `dylib-plugins` is off by default in the CLI; a library loads only from a path the user gave, canonicalized first so a bare name does not search the system's library paths ([`native.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-ext/src/plugin_loading/native.rs)). The marketplace has no native kind ([`listing.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/listing.rs), `Kind`) | verified |
| T | A native plugin built for another ABI corrupts memory | The ABI major is checked before the rest of the descriptor is read; only `repr(C)` data crosses; panics become errors in `export_dylib_plugin!` ([`abi.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-plugin-api/src/abi.rs)) | verified (tests: `another_major_is_refused_before_the_rest_is_read`, `a_dylib_built_for_another_abi_major_is_refused`) |
| E | A WASM module reaches the file system, network, clock or randomness | A module that imports anything is refused; the linker provides nothing ([`wasm.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-ext/src/plugin_loading/wasm.rs), `load_wasm_bytes`) | verified |
| E | A malformed module reaches an interpreter bug | wasmparser validates the whole module before wasmi reads it; wasmi's strict enforced limits; portable dispatch, not tail calls; fuzzed (`plugin_wasm`) ([plugin loading](plugin-loading.md)) | verified (validation), documented (dispatch) |
| D | A module loops for ever or allocates without bound | Fuel per call, instantiation included (50 million by default); a 64 MiB memory cap and 10,000 table elements, one memory, one table, one instance; growth past a cap traps; a module whose memory starts above the cap is refused; the module itself at most 16 MiB (`WasmLimits`) | verified |
| T | Calls share state, so one input affects another's output | A fresh store and instance for every call | verified |
| T | A module returns a pointer or length outside its memory | Reads are bounds-checked through wasmi's `Memory::data`; at most 4 MiB; UTF-8 required | verified |
| T | Plugin output drives the terminal: cursor moves, titles, OSC 52 clipboard writes, hyperlinks | Every control, ESC included, made visible in transform, highlighter and markup output; `fence-ansi` keeps SGR only and drops OSC ([`mod.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-ext/src/plugin_loading/mod.rs), [output hygiene](plugin-loading.md#output-hygiene)) | verified |
| S | A plugin shows one URL and links to another | Links and click meta are cleared from every style in plugin output and in highlighter spans (`without_links`, `clear_meta_and_links`) | verified |
| S | A runtime plugin replaces a built-in or another plugin's capability | `add_plugin`'s name rules and conflict check: a name already provided is refused, and nothing of the refused plugin is kept | verified (test: `duplicate_ids_and_conflicting_names_are_refused_and_nothing_is_kept`) |
| D | A highlighter returns millions of spans | At most 10,000 spans per call (`MAX_SPANS`); a span off a character boundary or with a bad style is skipped | verified (read; no test reaches the limit) |
| D | A `fence-markup` plugin returns markup that is slow to render, or nested deeply enough to end the process | Markup of more than 10,000 tags, 100 open at once or 100 parentheses in one handler tag is shown as plain text; in the core, more than 200 nested brackets are a markup error, as in Python `rich` (0.1.2) | verified (tests: `markup_past_the_tag_limits_is_shown_as_plain_text`) |
| S | Plugin output reads in a false order (bidirectional controls) | Written as `\u{202E}` in output of every kind (0.1.2) | verified (test: `plugin_output_shows_bidirectional_controls`) |

**Gaps:**

- **A WASM plugin still decides what the user reads.** A transform or
  highlighter can change or hide text within its output budget: the sandbox
  keeps it from the system, not from lying about content. The review should
  decide whether output shown from a community plugin is marked as such.
- **Time per render is bounded only per call.** A page with many fences
  calls a plugin once per fence, each with its own 50 million units of fuel;
  there is no budget per render or per process. **gap** (availability).
- **Load-time cost.** Validation is not fuel-metered, but wasmi translates
  each function lazily, on its first call: a 16 MB module loaded in 0.12 s
  in the review. **accepted** (0.1.2).
- **Native plugins in other hosts.** The Python package does not enable
  `dylib-plugins`, so the CLI is the only host of ours that can load one.
  **closed** (0.1.2). An app that enables the feature chooses the path
  itself.

## 2. The marketplace and its signer

Documented in [the listing format: Signing](marketplace.md#signing) and
[Key rotation](marketplace.md#key-rotation), [the Marketplace
page](../marketplace.md#mkt-trust) and [PLUGINS: the marketplace
client](../PLUGINS.md#the-marketplace-client-0022). Code:
[`crates/rich-marketplace`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/crates/rich-marketplace),
the CLI's [`marketplace.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/marketplace.rs),
and the marketplace repository's workflows, kept in
[`docs/marketplace-repo/`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/docs/marketplace-repo).

**Assets:** the main and backup signing keys; the GitHub App's
key, which publishes the signed index; the integrity of
`index.json`, every listing and every artifact; the user's install
directory (its lockfile, its state file and the installed files); which
packages a user believes are official.

**Trust boundaries:**

- a listing pull request (anyone) and `main` of the marketplace repository
  (a maintainer's merge);
- `main` and the signing job in the protected `marketplace-signing`
  environment (a required reviewer);
- the signing job and third-party code it runs (actions, pip and apt
  packages, rs-rich-cli's validator at `RS_RICH_CLI_REF`);
- the network (index, listings, key generations, artifacts on any HTTPS
  host) and the client;
- the install directory on disk and each later run that loads from it.

**Entry points:** `index.json` and `index.json.minisig`;
`keys/keys-N.json` and their signatures; `packages/ID.json`; artifact URLs;
`--marketplace`, `RICH_MARKETPLACE`, `--marketplace-keys`,
`RICH_MARKETPLACE_KEYS`, `--plugin-dir`, `RICH_PLUGIN_DIR`;
`marketplace.lock.json` and `marketplace.state.json`.

| | Threat | Mitigation | State |
|---|---|---|---|
| T | A mirror, proxy or compromised host serves a changed index | minisign `ED` signature by the main key, the key id checked first and revoked ids refused; the trusted comment's serial must equal the index's ([`index.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/index.rs), `verify_index`) | verified |
| T | An old, validly signed index is replayed (rollback, freeze) | The last accepted serial and hash are kept in `marketplace.state.json` per trust root (by its main key id), whatever location served the index; a lower serial, or the same serial with another hash, is refused; an index expires 30 days after it is signed ([`marketplace.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/marketplace.rs), `open`) | verified |
| T | A listing or artifact is swapped after signing | The index pins each listing's SHA-256, each listing pins each artifact's size and SHA-256; the download is read to at most the declared size and must match both ([`install.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/install.rs)) | verified |
| T | An installed file is changed on disk between runs | Each run checks every file against the lockfile before loading, and WASM is loaded from the bytes it checked ([`lockfile.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/lockfile.rs), `verify`; `load_entry`) | verified |
| T | A listing's id or file name writes outside the install directory | Ids are lowercase letters, digits and `-`; the file is `<id>/<id>-<version>.<ext>` with an alphanumeric extension; the lockfile accepts only two plain path components; the write is atomic through a temporary file beside it | verified |
| E | A package installs a native library | Installable kinds are WASM plugins, micro packs and themes; a crate is listed only. A WASM artifact is loaded in the sandbox at install and its manifest compared with the listing | verified |
| S | A community package passes as official | Reserved ids and names need a maintainer's label; tiers need `tier-approved` ([`check-listings.yml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/marketplace-repo/.github/workflows/check-listings.yml)); the CLI shows the tier and asks before installing unless `--yes` | documented (labels), verified (prompt) |
| T | A listing pull request weakens its own checks or reads secrets | The workflow and its scripts come from `main` (`pull_request_target`, 0.1.2), and only the pull request's listings and artifacts are taken from it, as data; read-only token, no secrets. A pull request's own scripts are tested apart, in `check-scripts` | documented (applies once the marketplace repository takes the change) |
| S | A leaked main key signs a malicious index | The backup key, kept offline, signs a new generation that revokes the main key; clients walk the chain one generation at a time, and a revoked key never returns ([`keys.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/keys.rs), `rotate`) | verified |
| S | A rotation replaces the backup key with only the backup's signature | A generation signed by the backup alone must revoke the main key and keep the same backup | verified |
| E | The signing job's secrets are taken by a merged listing or a scheduled run | The `marketplace-signing` environment runs from `main` only, after a required reviewer; the key is written to a mode-600 file in `$RUNNER_TEMP` and removed; its shape, never the key, is printed ([`sign-index.yml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/marketplace-repo/.github/workflows/sign-index.yml)) | documented (environment rules are GitHub settings) |
| D | A huge index, listing or artifact exhausts memory | Every fetch has a byte bound (index, listing, keys, signature; artifact at most its declared size and its kind's maximum); one 60-second budget for a download and its redirects | verified |
| I | Installs reveal what a user installs | Nothing is sent but the downloads themselves; download counts and ratings live in `stats.json`, outside the signed index, and `rich` never reads them ([Marketplace: Trust](../marketplace.md#mkt-trust)) | documented |

**Gaps:**

- **Supply chain of the signing job.** Its actions were pinned by tag, not
  by commit; `jsonschema` was installed from PyPI unpinned, in the same job
  that later receives the key; the validator was fetched from rs-rich-cli
  at `RS_RICH_CLI_REF`, `main` unless the variable was set. Now every
  action in [`sign-index.yml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/marketplace-repo/.github/workflows/sign-index.yml)
  is pinned to a full commit SHA, `jsonschema` and its dependencies are
  installed only from
  [`requirements-signer.txt`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/marketplace-repo/.github/requirements-signer.txt)
  with `--require-hashes`, and `RS_RICH_CLI_REF` defaults to the commit of
  rs-rich-cli's `release-0.0.23` tag (`check-listings.yml` too). Applies
  once the marketplace repository takes the change. **mitigated**
  (0.0.24). Left: `minisign` still comes from Ubuntu's signed apt archive,
  and the other marketplace workflows (no signing secrets) still pin
  actions by tag.
- **Revocation needs the client to see the next generation.** Key
  generations are fetched from the same location as the index. A client
  pointed at a location that withholds `keys-N+1.json` (a stale mirror, a
  `RICH_MARKETPLACE` the attacker chose) kept trusting a revoked main key,
  even when another location had already shown it the revocation, because
  the walk's starting point was kept per location. It is now kept per trust
  root, so once any location has served a revoking generation, an index
  signed by the revoked key is refused everywhere, with an error saying the
  location is stale or withholding keys. Since 0.1.2 a generation is
  remembered as soon as it verifies, even when the index beside it is then
  refused, and a revoked key's serials no longer hold back the next key's
  (`a_revocation_is_kept_when_the_index_is_refused`,
  `a_serial_signed_by_a_revoked_key_is_not_remembered`)
  ([`marketplace.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/marketplace.rs),
  `open`, `stale_keys_hint`; tested in
  [`plugin_marketplace.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/tests/plugin_marketplace.rs)).
  **mitigated** (0.0.24) for a client that has seen the revocation. Left,
  by design: a client that never has depends on the compiled-in generation,
  so a revocation is followed by a release that compiles in the new one. A
  signed "current generation" field in the index was considered and not
  added: the index is signed by the main key, so a holder of a leaked main
  key could write any value there.
- **The state file was a trust anchor.** `marketplace.state.json` cached
  the newest verified key generation as a key set, read back without
  re-verification and checked only against the root's main key id, and the
  install directory was made with the default permissions (`umask`). The
  state now keeps the generations as their `keys-N.json` files and
  signatures, verified again from the trust root (compiled in, or the one
  named) whenever they are read; a chain that does not verify is dropped
  with a warning, so the file can take the walk back to the root but never
  add a key. A 0.0.23 cached key set is not read. Directories the
  marketplace creates are mode 700 on Unix (`create_private_dir_all`). Same
  links as above. **mitigated** (0.0.24). Write access to the install
  directory still lets someone change what is installed, as the lockfile's
  entry below says.
- **`RICH_MARKETPLACE_KEYS` and `--marketplace-keys` replace the trust
  root** with any file. That is their purpose (a private marketplace); an
  environment variable is, however, easy to set in a shared shell profile
  or CI. Every `rich plugin` command that uses a root other than the
  official one says so on standard error (or in the JSON report's
  `notices`), naming the file and its main key, and `rich doctor` reports
  the root in use. **mitigated** (0.1.0).
- **Micro packs are checked at registry load, then read by path** when
  their images are drawn, so a file swapped after the check is read
  unchecked. Low: it needs write access to the install directory. **gap**.
- **The GitHub App** that pushes the signed index is in use: its key is a
  secret of the `marketplace-signing` environment and its token is made in
  the signing job. The App's permissions are GitHub settings, checked by the
  maintainer. **documented**.
- **The approval labels are not tied to a commit.** A listing changed after
  a maintainer labelled it keeps the label, so the reviewer reads the diff
  again before merging. **gap** (low).

## 3. `rich serve` and rs-rich-web

Documented in [Serving an app to a browser: Security](../guide/intuituive/web.md#security).
Code: [`crates/rich-web/src`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/crates/rich-web/src)
(`server.rs`, `http.rs`, `isolate.rs`, `pty.rs`, `session.rs`) and the
CLI's [`serve.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/serve.rs).

**Assets:** whatever the served app or program can do: for `rich serve --
bash`, a shell as the user. The token. The server's availability. The
browser's clipboard.

**Trust boundaries:**

- the network (or other local users) and the HTTP server;
- any web page in the user's browser and the server's WebSocket on a
  loopback port;
- the server and each session's process (Unix: its process group;
  Windows: a job object);
- a served program's output and the page (xterm.js).

**Entry points:** the HTTP request line and headers (`Host`, `Origin`, the
`token`, `cols`, `rows`, `renderer` parameters); WebSocket frames (keys,
pastes, mouse, resizes, acknowledgements); the loopback port each session's
process connects back to; `RS_RICH_WEB_SESSION`.

| | Threat | Mitigation | State |
|---|---|---|---|
| E | Someone on the network opens a session | Listens on `127.0.0.1` by default; any other address prints a warning ([`serve.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/serve.rs)) | verified |
| S | A request without the printed address opens a session | A 128-bit token from the OS's random source, required by the page and the upgrade, compared in constant time ([`server.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-web/src/server.rs), [`http.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-web/src/http.rs), `same_token`) | verified |
| S | Another site's page opens a WebSocket to the local port (cross-site WebSocket hijacking) | The `Origin` must be `http://` plus the `Host` the request was sent to, and that `Host` must be one the server answers to (the bound address or `localhost`; bound to all interfaces, the machine's names and addresses and `--allow-host` names); or an origin given with `--allow-origin`. No origin, no session (`origin_allowed`) | verified |
| S | DNS rebinding makes the attacker's name resolve to `127.0.0.1` | For a loopback or specific address, `Host` must be that address or `localhost`; bound to all interfaces, one of the machine's names and addresses or an `allow_host` name (0.0.24) | verified |
| T | The page is framed, or loads another site's script | CSP `default-src 'none'`, scripts and styles from itself, `connect-src` to itself, `frame-ancestors 'none'`, `X-Frame-Options: DENY`; xterm.js is vendored, nothing from a CDN; the title is HTML-escaped and the `Host` filtered before it enters the CSP | verified |
| D | Slow or many connections, or many tabs | 10 seconds to send a request; 64 pending at most, then `503`; sessions capped (8 by default) | verified |
| D | A huge frame or a flood of input | WebSocket messages and frames at most 1 MiB; terminal size bounded (`MAX_CELLS`); output backpressure (`max_buffered`) and 1 MiB of unread input; a page with too many styles is told to forget them (0.1.2) | verified (tests: `output_waits_for_a_slow_page`, `a_paste_flood_waits_in_the_network_not_in_the_server`, `a_message_past_the_limit_ends_the_session`, `styles_are_forgotten_past_a_limit_and_every_line_sent_again`) |
| E | A crashing or runaway app takes down the server or other tabs | One process per session by default, killed with its process group or job object; optional memory and CPU caps on Unix ([`isolate.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-web/src/isolate.rs)) | verified (tests on Unix: `a_crash_ends_its_own_session_only`, `running_out_of_memory_ends_its_own_session_only`, `sigkill_of_the_server_leaves_no_orphan`; on Windows: `killing_the_server_leaves_no_orphan`) |
| T | Pasted text ends its bracketed paste early and is read as keys by the served program | Both pages, and the server, take every control character but tab, line feed and carriage return out of a paste (0.1.2) | verified (tests: `both_pages_take_controls_out_of_a_paste`, `a_message_that_is_one_paste_stays_one_paste`) |
| D | A closed tab whose program was not reading keeps its session and its place | The page is pinged while input is held, and the session ends a few seconds after it goes (0.1.2) | verified for programs (test: `a_page_that_goes_with_input_unread_ends_its_session`), unverified for apps |
| S | Another local process connects to a session's loopback port first | The child proves itself with a secret from its environment and the server answers with a second one; 2 seconds to send it | verified |
| T | A served program's output writes the browser's clipboard | OSC 52 is honoured for apps only, never for programs, whose output can hold anything ([`app.js`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-web/assets/app.js)) | verified |

**Gaps:**

- **No TLS, and the token travels in the URL.** It is in the printed
  address, the browser's history and any proxy's access log, and lasts as
  long as the server. Behind a reverse proxy, the proxy's logs need care.
  Consider moving the token to a cookie or the first WebSocket message after
  the page loads. **gap** (documented as "use a proxy with TLS").
- **Bound to all interfaces,** any `Host` was accepted as long as the
  origin matched it, so DNS rebinding was stopped by the token alone. The
  server now keeps a `Host` allow-list there too: the loopback addresses,
  `localhost`, the machine's name (and `NAME.local`), the address each
  connection arrived on, and names given with `Server::allow_host` (`rich
  serve --allow-host`)
  ([`http.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-web/src/http.rs),
  `allowed_hosts`, `connection_hosts`; tested in
  [`serve.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-web/tests/serve.rs)).
  **mitigated** (0.0.24).
- **Session processes inherit the server's whole environment,** secrets
  included; a served program can read them. Document it, or offer an
  allow-list. **gap** (low).
- **xterm.js's handling of links (OSC 8) and other OSC strings** in a served
  program's output: the vendored xterm.js 6.0.0 asks before it opens a
  link, showing the address, and opens it without access to the page. No
  other OSC string reaches the browser. **verified** (read, 0.1.2).
- **Resource caps on Windows** (memory and CPU) are Unix-only. **gap**
  (documented).

## 4. Noctiluca and Chrome

Documented in [Privacy and security](../guide/noctiluca/privacy.md) and
[the browser design: Security](browser.md#security). Code:
[`crates/noctiluca/src`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/crates/noctiluca/src)
(`cdp.rs`, `clean.rs`, `url.rs`) and rs-rich-embed's
[`chrome.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-embed/src/chrome.rs).

**Assets:** the browser profile (cookies, storage, history), above all a
kept one with signed-in sessions; local files reachable as `file://`; the
user's terminal; what the user believes about a page (its real host, which
link goes where); the DevTools channel, which controls the whole browser.

**Trust boundaries:**

- a web page (inside Chrome's sandbox) and Noctiluca's process: everything
  the page says arrives as DevTools JSON;
- Noctiluca and the user's terminal;
- other local processes and users and the DevTools endpoint;
- an agent or script and the control socket
  ([#816](https://github.com/buchochelliq-labs/rs-rich-cli/issues/816),
  `--control`), and other local users and that socket;
- with `--ssh HOST`: this machine and the SSH server, which carries every
  request; and other local users and the tunnel's loopback port.

**Entry points:** DOM snapshots and accessibility trees; titles, URLs, link
targets, alt text, option labels, dialog text, download names; the
bookmarks file; DevTools events (`Runtime.bindingCalled`,
`Browser.downloadWillBegin`); the address bar; Chrome's switches; `--chrome`
and `RICH_EMBED_CHROME`; `--ssh HOST`, `--ssh-arg` and what ssh writes on
standard error; the control socket's requests; the screencast's pixels in
the pixel view.

| | Threat | Mitigation | State |
|---|---|---|---|
| T | Page text drives the terminal (escape sequences) or styles itself with rich markup | C0, C1 and DEL removed from everything a page says, and square brackets shown as text, never read as markup ([`clean.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/noctiluca/src/clean.rs); [page text is cleaned](../guide/noctiluca/privacy.md#page-text-is-cleaned)) | verified (tests: `no_control_character_survives`, `page_markup_is_escaped`, `escape_sequences_in_a_page_reach_nothing` in a live Chrome) |
| S | Text reads in a false order (`exe.png` for `gnp.exe`), or a host is confusable | Bidirectional overrides, embeddings, isolates and marks removed; the real host shown, punycode for confusable names ([browser design](browser.md#security)) | documented |
| S, I | Text the user cannot see (zero-width and other invisible format characters, tag characters) hides words in a name or reaches an agent unseen | Page text drops every character rs-rich-ext's `control_picture` lists, the Mongolian vowel separator, and tag characters outside a subdivision flag; joiners and variation selectors stay one at a time, where text needs them, and letters drawn as a blank are dropped (0.1.2). Socket replies and Ctrl+G's line show any format character left as `\u{…}` (`clean::visible`) (0.1.0, #961) | verified (tests: every code point below U+30000 and the tag block, the socket's replies) |
| T | Ctrl+G's text acts as keys in the pane it is sent to (a line end, an escape, shell expansion) | One line, every control character a space, each page field single-quoted; sent as a bracketed paste (tmux `set-buffer` + `paste-buffer -p`, kitty `--stdin --bracketed-paste=auto`, so no escape is read in it, WezTerm's `send-text`); `send = "pane"` is opt-in (0.1.0, #961) | verified (tests per adapter; tmux live), unverified (kitty and WezTerm live) |
| D | A page holds unbounded memory or time through its size | One DevTools message is at most 256 MiB (rs-rich-embed); the model keeps 20,000 blocks, 20,000 controls and 2,000 media, then marks the page truncated; `bookmarks.toml` is read up to 4 MiB and 10,000 bookmarks, `config.toml` up to 1 MiB; the crate docs' `# Limits` (0.1.0, #961) | verified (tests) |
| E | Page script reaches Noctiluca's process | No page script runs there; the page is read by two DevTools calls it cannot observe; Noctiluca's one script runs in an isolated world and reports only "something changed" | documented |
| E | Chrome's sandbox is turned off | Every switch that turns any part of it off (`--no-sandbox`, `--disable-*sandbox*`, `--single-process`, `--no-zygote`, `--in-process-gpu`, any spelling), and a `--disable-features` or `--enable-features` list that names a sandbox, is dropped, even from `unchecked_args`, so Noctiluca cannot run as root ([`chrome.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-embed/src/chrome.rs), `turns_sandbox_off`, `never_passed`) | verified |
| E | A caller's switch weakens the browser otherwise (`--disable-web-security`, `--allow-file-access-from-files`, `--load-extension`) | `ChromeEngine::args` passes only switches on `ALLOWED_SWITCHES` (language, proxy, resolver, user agent, scale, …; Noctiluca's five tunnel switches are on it); anything else needs `unchecked_args`, documented as the app's to answer for (0.1.0, #959) | verified (tests) |
| E | Another process drives the browser through DevTools | Linux and macOS: `--remote-debugging-pipe`, no port; every `--remote-debugging-*` switch and `--remote-allow-origins` from the caller is dropped. Windows: a random `127.0.0.1` port, reachable by local users, used only when the app opts in (`allow_debugging_port`); without it the engine does not start (0.1.0, #959) | verified (Unix; the Windows refusal by a test of the port wire) |
| E | An app's DevTools call changes the engine's own state under it (the screencast, the viewport, downloads, history) | `DevTools::call` refuses the reserved methods with `DevToolsError::Reserved`; the list is in `DevTools`'s docs (0.1.0, #959) | verified (tests) |
| D | A page makes the app hold unbounded memory through DevTools | One message is at most 256 MiB on the pipe and on the WebSocket alike; a larger one ends the connection. A `listen` channel holds 4,096 events and counts what it drops. Screencast frames are JPEG only, decoded within the size asked for (0.1.0, #959) | verified (tests) |
| I | Cookies and storage outlive the run, or other users read them | A new temporary profile per run, mode 700, removed on quit, signals and panics; a kept profile is opt-in (`--profile NAME`), private, under the data directory ([the browser profile](../guide/noctiluca/privacy.md#the-browser-profile)); an existing kept profile or quarantine directory that is not the user's, or that others can enter, is refused (0.1.0, #959: `check_private`) | verified (mode, creation, the refusal), documented (removal) |
| T | A page writes files through downloads | Downloads are denied (`Browser.setDownloadBehavior`); Noctiluca sets no quarantine, and its library has no option to (`ChromeOptions` has no quarantine since 0.1.0, #961) | verified |
| E | A library caller weakens the browser without knowing it | `ChromeOptions` has no switch list, no quarantine and no DevTools handle in its API (0.1.0, #961): only the binary's `--ssh` adds switches, all on rs-rich-embed's list | verified (API snapshot) |
| I | A kept profile lands in a directory other users share | `--profile` with no data directory (no `HOME`, no absolute `XDG_DATA_HOME`) is refused rather than placed in the temporary directory; an existing profile directory that is not the user's, or that others can enter, is refused by rs-rich-embed (0.1.0, #959 and #961) | verified (tests) |
| I | Password fields reach the screen, the model or `--dump` | Never read; shown as a fixed mask; the change-watcher leaves them out | verified (tests: `a_password_value_never_enters_the_model`, `a_form_field_commits_its_draft_and_a_password_stays_masked`) |
| I | Other local users read the history, the session or the bookmarks | Written 0600 in a 0700 directory; files an earlier version left readable are tightened (0.1.2) | verified (tests: `the_files_and_the_directory_made_for_them_are_the_owners_only`, `files_kept_by_an_earlier_version_become_the_owners_only`) |
| I | A run stopped by a signal leaves its temporary profile behind | `--dump`, and a run stopped before its session starts, end the browser and remove the profile on SIGINT, SIGTERM and SIGHUP (0.1.2) | verified (tests: `a_dump_stopped_by_a_signal_ends_its_browser_and_removes_its_profile`), unverified (SIGQUIT) |
| I, T | A page watches or changes what the user searches for in it | Find runs in the isolated world, out of the page's reach (0.1.2) | verified (test: `find_text_does_not_run_the_pages_own_methods`) |
| D, S | A page stops itself with a dialog, or runs on in a window nobody sees | Dialogs are dismissed and windows closed as they open, and the status bar says so (0.1.2) | verified (tests: `a_dialog_and_a_window_are_answered_and_said`, `chrome_goes_on_after_an_alert_and_keeps_no_window`) |
| E | A page navigates to `file://` or `chrome://` | Links are followed by clicking them in the page, so Chrome's own rules apply; only the user's address bar and bookmarks call `Page.navigate` directly | verified (link path; Chrome refused `file://` and `chrome://` from a `data:` page by hand in the review) |
| I | A script or an agent, steered by page text, opens local files through the control socket | The socket's `open` takes `http`, `https`, `about:`, keywords and searches; another scheme needs `[agent] schemes` (0.1.0, #961); `--read-only` refuses `open` | verified (tests) |
| I | Noctiluca phones home | No telemetry, update check or account of its own; searches go to the configured engine. Chrome is a separate program and may make requests of its own, such as for its components | documented |
| E | `--ssh`'s host is read as an ssh option (`-oProxyCommand=…` runs a command) | A host starting with `-`, or with spaces or control characters, is refused; the host goes after `--`; the user's own options only through `--ssh-arg` ([`ssh.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/noctiluca/src/ssh.rs), `check_host`) | verified |
| I | `--ssh`'s tunnel is reachable from the network | `-D 127.0.0.1:PORT`: loopback only, whatever `GatewayPorts` says; nothing listens on any other address | verified (arguments) |
| I | Another local user finds the tunnel's port | The port is drawn at random from the system's randomness among 10 000–65 535, not taken in the kernel's order (`random_port`); a Unix-socket forward is not an option, as Chrome takes only a TCP SOCKS proxy. This narrows the gap below; it does not close it | verified (the draw) |
| S, I | Another local user's program takes the tunnel's port first and sees every request | `ExitOnForwardFailure=yes`, so ssh fails rather than run without the port; ready only once the port answers SOCKS5 while ssh lives; on Linux the listener's owner in `/proc/net/tcp` must be this user, or Chrome is not started (`listener_uid`); it is checked for as long as Noctiluca runs, and Noctiluca holds the port itself while ssh is down (0.1.2) | verified (Linux tests: `a_port_that_becomes_another_users_is_given_up_whenever_it_happens`, `a_dropped_tunnel_s_port_is_held_until_ssh_is_started_again`) |
| I | Requests leave this machine directly despite `--ssh` (DNS, WebRTC, QUIC, loopback) | Chrome's resolver maps every name to "not found" but the proxy's own address, so names go to the far side (SOCKS5 remote DNS); `<-loopback>` sends loopback through the proxy; WebRTC only over the proxy (`disable_non_proxied_udp`); QUIC off (`chrome_switches`) | verified (switches), unverified (Chrome's behaviour: the live test needs Chrome) |
| T | ssh's messages corrupt the screen, or carry escapes | ssh's standard error is read on a thread, kept (eight lines) and cleaned (`clean`) before the status bar shows one; prompts go to `/dev/tty` before the browser takes the screen; a reconnect never prompts (`BatchMode=yes`) | verified |
| D | A killed Noctiluca leaves the tunnel running | The tunnel is a child, killed when the `Tunnel` drops; on Linux `PR_SET_PDEATHSIG` stops it if Noctiluca dies | verified (drop), documented (death signal) |
| S, E | Another local user drives the browser through the control socket | Off unless asked (`--control`, `--read-only`, `[agent] control`); the socket's directory is the user's own, mode 700, made with that mode before the bind, and an existing one that is another user's, open to others or a link is refused; each peer's user is checked where the platform tells (`SO_PEERCRED`, `getpeereid`), and the client checks the server's (`noctiluca::control::socket`, rs-rich-interact's `control` until 0.1.0: `private_dir`, `peer_allowed`). On Windows (0.0.25) the transport is rs-rich-ext's `local_socket`: a named pipe whose security descriptor is `O:<sid>D:P(A;;GA;;;<sid>)` (the user owns it; a protected DACL grants the user's SID alone, nothing inherited, not Administrators or SYSTEM), made with `FILE_FLAG_FIRST_PIPE_INSTANCE` and `PIPE_REJECT_REMOTE_CLIENTS`; its name (`\\.\pipe\rich-local-` and 128 bits from `BCryptGenRandom`) is in an address file at the socket's path, in a directory made with a DACL granting the user alone (`D:P(A;OICI;FA;;;<sid>)`) and refused when it grants anyone else; the client checks the pipe's owner is the user before it writes, and connects at `SECURITY_IDENTIFICATION`; the server checks the client process's user where Windows lets it read the token | verified (tests: the mode, an open or linked directory refused, the peer check; on Windows the pipe's and the address file's owner and DACL, the anonymous logon refused by the pipe and the directory, a name taken first refused) |
| T | A symbolic link redirects the socket to another file | The socket path and its directory are read without following links (on Windows any reparse point is refused, opened with `FILE_FLAG_OPEN_REPARSE_POINT`); a link is refused by the server and the client, and a file that is not a left-over socket of the user's is never replaced | verified (tests; Windows links unverified: making one needs a privilege CI's tests do not take) |
| S, I | A planted address file (Windows) sends the client to another pipe, or to another machine (which would receive the user's credentials) | The client reads only an address file of the user's, at most 256 bytes, whose second line is `\\.\pipe\rich-local-` and 32 lowercase hex digits: never a UNC path or another program's pipe; then the pipe's owner must be the user | verified (tests: a remote name and other forms refused) |
| E | A read-only session changes the page | The server refuses every verb marked as changing anything before the handler runs; unknown verbs are refused too | verified (tests: every changing verb refused, the page untouched) |
| D | A client holds the socket or floods it | Requests of at most 64 kB, replies of at most 16 MB, 5-second read and write timeouts, at most 8 connections answered at once | verified (tests: an oversized request, a silent client) |
| I | The control socket is reachable from the network | A Unix socket, or a local named pipe with `PIPE_REJECT_REMOTE_CLIENTS`; nothing listens on a port | verified (by construction) |
| S, I | Another local user's program takes `BrowshEngine`'s port first, or uses its server | rs-rich-embed's Browsh engine (feature `browsh`; Noctiluca does not use it) starts Browsh on a free port of `127.0.0.1` chosen per engine, not a fixed one; on Linux the listener's owner in `/proc/net/tcp` must be this user before a page is asked for; answers are read up to 16 MiB; `end_all` ends it. Browsh's server has no authentication, so while it runs other local users can reach it: documented on the engine (0.1.0, #959) | verified (Linux owner check, tests), documented (shared machines) |
| T | The pixel view's frames carry escapes to the terminal | The page's pixels are only pixels: Noctiluca encodes them itself into Kitty's protocol (`rich_art::tiles`, `Picture`); nothing the page says reaches those escapes | documented |

**Gaps:**

- **Extra Chrome switches.** Closed in 0.1.0 (#959): `args` is an
  allow-list, and the rest goes through `unchecked_args`, which never
  passes a sandbox, DevTools or remote-origins switch. **closed**.
- **DevTools on Windows** still listens on a port, behind the app's
  opt-in, until Chrome's pipe can be passed there (its two inheritable
  handles). **gap** (medium on shared Windows machines, opt-in).
- **Downloads by quarantine** are designed (ask first, a cleaned name, never
  run) but not wired into Noctiluca; when they are, the review covers the
  quarantine's location, its permissions and the move. **planned**.
- **The agent-control CLI (#816):** in, with the rows above. What is
  left:
  - **Windows:** the named pipe (0.0.25) is in, with the rows above.
    Another *real* user's refusal is shown in CI by the anonymous logon's
    token, not a second account (a hosted runner cannot log on as one
    without a password store); the decision is the same DACL check.
    **verified** (anonymous logon), unverified (a second account).
  - **Page text reaches the agent.** A snapshot is the page's own text,
    cleaned of control and invisible characters but not of meaning, so a
    page can write instructions aimed at an agent, in plain sight. The agent must treat it as data. With
    a kept profile, a session that is not read-only lets an agent act
    signed in; Noctiluca prints a note when both are on. **gap** (medium):
    consider refusing control with a kept profile unless the user says so.
  - **Repudiation.** Every action shows in the status bar as it happens,
    but nothing is written to a log that outlives the session. **gap**
    (low).
- **The SGR-Pixels mouse (#819):** no new parser. A report in pixels has
  the same shape as one in cells (`CSI < b ; x ; y M`), so crossterm's,
  termion's and termwiz's own SGR parsers read it; the session divides it
  back into cells by the cell size the kernel's window size gives
  (never by 0: no size, no pixel mode) and clamps what overflows. The one
  new answer, DECRQM's for mode 1016, goes through the start-up query's
  existing reader. A page sees only where it was clicked, inside the box
  clicked (`ClickAt`, kept inside the element's border box), which a
  click at the cell's centre already told it. **verified** (PTY tests).
- **Terminal hosts' APIs (#820):** `noctiluca::host` (rs-rich-interact's `host` until 0.1.0) talks to the
  terminal's own control channel (terminal-browser's socket, tmux, kitty's
  or WezTerm's remote control, zellij), which can run commands and type
  into panes. What holds:
  - **Commands are words:** every adapter runs its program with an
    argument list, never `sh -c`; tmux, which hands a pane's command to a
    shell, gets each word single-quoted (`shell_quote`, tested against
    `sh` with `$(…)`, `;` and quotes). **verified**.
  - **Only methods the terminal lists** in `hello` are sent; the rest fail
    before anything is written. **verified** (a fake socket server).
  - **Only this user's socket:** a path that is not a socket, or is
    another user's, is refused; a reply is read up to 1 MB with a 5 s
    timeout, and parsed by serde_json; the reply and its panes have a
    fuzz target (`terminal_host`). **verified**.
  - **Who calls it:** Noctiluca for `--split`, which runs its own binary
    with the user's own command line, and for Ctrl+G's "send to agent"
    (`send = "pane"`, opt-in), a user's action whose content is the
    page's: one line, quoted, a bracketed paste (the row above). Reviewed
    in 0.1.0 (#961). **verified** (tests per adapter).
  - **`TERMINAL_BROWSER_TERMINAL_SOCKET` and `TMUX` come from the
    environment:** whoever sets them already runs as the user.
    **accepted**.
- **`--ssh HOST` (#817):** Chrome and the profile stay on this machine;
  the SSH server carries every request and resolves every name, as a
  network would (HTTPS stays end to end; plain HTTP is readable there).
  Gaps that remain:
  - **Other local users can use the tunnel** while it runs: `ssh -D`
    takes SOCKS5 with no authentication, and Chrome cannot speak SOCKS5's
    password method (nor use a Unix-socket proxy), so a user of this
    machine who finds the port reaches the remote's network as you. The
    port is now drawn at random, which makes it harder to find, not
    impossible. Documented in the guide (on a shared machine, run
    Noctiluca on the remote instead). The fix is a relay of
    Noctiluca's own on the port that checks each connection's owner (in
    `/proc/net/tcp` on Linux) and forwards over ssh's control socket
    (`-W`). **gap** (medium, shared machines only).
  - **A kept profile mixes the two `localhost`s:** `--profile` with and
    without `--ssh` shares one site's cookies and storage between this
    machine's `localhost` and the remote's. Warned on start and
    documented. **accepted**.
  - **macOS and Windows** have no listener-owner check (no
    `/proc/net/tcp`), and no death signal for ssh. **gap** (low).
- **Bot checks:** the `Runtime` domain is visible to pages; accepted and
  documented, not a security gap.

## 5. rs-rich-embed's PTY host

Code: [`host.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-embed/src/host.rs)
(`PtyHost`, `LocalPty`), [`term.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-embed/src/term.rs)
and [`pane.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-embed/src/pane.rs);
the emulator is rs-rich-record's (vt100).

**Assets:** the user's real terminal; the host app's availability; the
child's process tree.

**Trust boundaries:** the child program's output and the host app's screen;
the host app and the child (the child runs as the user, unsandboxed: it is
the program the app chose to run).

**Entry points:** every byte the program writes; its exit; resizes and
input the app forwards.

| | Threat | Mitigation | State |
|---|---|---|---|
| T | The program's escape sequences reach the real terminal (title, clipboard, hyperlinks, queries) | Its output goes into the VT emulator; the pane draws only each cell's text and its colours and attributes, rebuilt as rich segments, so no sequence passes through ([`term.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-embed/src/term.rs), `lines`); images are read and dropped, never decoded | verified |
| S | Text in a cell reads in a false order, or passes for other text (bidirectional controls, zero-width characters) | Control characters never reach a cell; invisible format characters are taken out of each cell's text, keeping its columns (0.1.0, #959: `hidden`) | verified (tests) |
| T | A paste carries keys or ends a bracketed paste early | Every control character but tab, CR and LF is taken out of a paste, Esc included, so no end marker can be in it or be formed (0.1.0, #959: `paste_bytes`) | verified (tests) |
| E | Ending a program signals another process that took its id | The waiter reaps under the lock `kill` and `end_all` take, and marks the program reaped in the same step; nothing is sent after (0.1.0, #959) | verified (tests) |
| T | A malformed sequence crashes the emulator | The VT emulator is fuzzed (`vt`); a character wider than the screen shows as `?` (0.1.2) | verified |
| D | A short sequence makes the emulator work or allocate far beyond the screen (huge counts, a huge image) | Counts are cut to the screen's size, an image keeps only the cells on the screen, and Sixel is decoded in linear time (0.1.2) | verified (tests in rs-rich-record) |
| D | A program that keeps changing colours grows the app | A pane keeps at most 4,096 styles (0.1.2) | verified (test: `styles_kept_are_bounded`) |
| D | A program floods output | Output is read on the host's thread into a buffer of 16 MiB, the oldest dropped; rs-rich-web's sessions add backpressure. Input is held up to 1 MiB. Scrollback is bounded (`DEFAULT_SCROLLBACK`, at most 100,000 rows) | verified (tests) |
| D | A program that ignores SIGHUP outlives the app | Hung up on, then its process group killed with SIGKILL a second later; `end_all` kills every group at once on the app's way out; when the program itself ends within that second, what it started in its group is killed too (0.1.2); on Windows a job object per program ends the tree (0.1.0, #959) | verified (Unix), unverified (Windows) |
| I | The program reads the app's environment | It inherits the app's environment, with `TERM=xterm-256color` | verified (by design) |

**Gaps:**

- **Cell text itself:** vt100 drops C0 and C1 controls before a cell, and
  the pane takes invisible format characters out (0.1.0). **closed**.
- **Queries the emulator answers** (device attributes, cursor position):
  a program learns only what any terminal would tell it. **verified**
  (test: `queries_are_answered`).
- **Windows:** ConPTY's behaviour, and the job object that ends the
  child's tree there (0.1.0). **unverified** (no Windows run).

## 6. TLS, certificates and redirects

Code: rs-rich-marketplace's [`tls.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/tls.rs),
[`redirect.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/redirect.rs)
and [`transport.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/transport.rs),
used by the marketplace, `rich URL` (the CLI's `fetch_url`) and the
marketplace's download statistics. Chrome does its own TLS.

**Assets:** the integrity and confidentiality of fetched documents; the
user's terminal (for `rich URL`); the client's availability.

**Trust boundaries:** the network and the client; the system's certificate
store and the bundled roots.

**Entry points:** server certificates; status lines, headers and
`Location`; bodies, including compressed ones.

| | Threat | Mitigation | State |
|---|---|---|---|
| S | A network attacker serves a forged certificate | rustls through ureq, verification always on; the system's store (the platform verifier), Mozilla's bundled roots only when that store cannot be used ([`tls.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/tls.rs), `may_be_trust`) | verified |
| T | A redirect downgrades a marketplace download, or a `rich URL` fetch, to `http://` | Marketplace downloads and statistics are HTTPS only, redirects included; ureq's own redirects are off and each hop is checked ([`redirect.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/redirect.rs), `get_following`); `rich URL` refuses `https://` to `http://` (0.0.24) | verified |
| D | Endless redirects or a slow server | At most five hops for the marketplace (ten for `rich URL`, three for statistics); one overall deadline for the whole chain and its body | verified |
| D | A decompression bomb | `rich URL` caps the decoded body at 16 MiB; the marketplace reads at most the declared size after decoding | verified |
| T | TLS-inspecting proxies break verification | Accepted: their root is in the system's store, and the marketplace's trust comes from signatures and hashes, not TLS | documented |

**Gaps:**

- **The bundled fallback could override the system's decision.** Any TLS
  or I/O failure with the system's store was retried with the bundled
  roots, so a root removed from the system store on purpose, or a
  revocation the platform verifier enforced, could be overridden. The
  bundled roots are now tried only when the system store cannot be used
  at all (no CA certificates loaded, or no platform verifier); a
  certificate the system's verifier refused stays refused
  ([`tls.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/src/tls.rs),
  `may_be_trust`; tested in
  [`https_trust.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-marketplace/tests/https_trust.rs)).
  **mitigated** (0.0.24).
- **`rich URL` followed a redirect from `https://` to `http://`** (as
  upstream's `requests` does). It now refuses one before requesting it, with
  an error naming both addresses; an `http://` URL given as such is still
  fetched ([`lib.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/lib.rs),
  `fetch_url`; tested in
  [`url_fetch.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/tests/url_fetch.rs);
  [DIVERGENCES §50](../DIVERGENCES.md#50-rich-url-no-https-downgrade-and-fetched-content-is-sanitized)).
  **mitigated** (0.0.24).
- **`rich URL` rendered fetched content unsanitized** in upstream's modes,
  so a server could send escape sequences to the user's terminal (titles,
  OSC 52 clipboard writes, OSC 8 links). Content fetched from a URL is now
  sanitized by default in every mode, `rich chart` and `rich profile`
  included; `--no-sanitize` opts out (same links as above). **mitigated**
  (0.0.24).
- **No certificate pinning** for the official marketplace. Not needed while
  signatures carry the trust; recorded so the review confirms it.

## 7. ACP agents for Cornacai

Code: [`rich-acp`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/crates/rich-acp/src)
(the connection, the workspace check) and
[`cornacai`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/crates/cornacai/src)
(the app, its prompts). Cornacai is a front end for coding agents over the
Agent Client Protocol (JSON-RPC on stdio). Its rules are in its
[design note](cornacai.md); this section was checked against the code and
its tests in the 0.1.2 review.

**Assets:** the user's workspace and everything outside it; the commands
the client runs for the agent; the user's attention and consent (permission
prompts); the user's terminal.

**Trust boundaries:**

- the agent process and Cornacai. ACP does not sandbox the agent: it runs
  with its own process's permissions, so Cornacai guards only what the agent
  asks the *client* to do;
- the agent's text (and anything it read: files, web pages, tool output,
  any of which may carry prompt injection) and the user's screen;
- the workspace and the rest of the file system.

**Entry points:** `initialize`'s answer, `session/update` notifications
(text, tool calls, plans, diffs), `session/request_permission`,
`fs/read_text_file`, `fs/write_text_file`, `terminal/*`; the agent's launch
command, from the command line, the user's configuration or the
marketplace's `agent` kind.

| | Threat | Mitigation | State |
|---|---|---|---|
| E | The agent uses a file or terminal method it was not offered | rs-rich-acp offers nothing by default and answers "method not found" before the app sees the request. Cornacai offers reads, writes and commands unless `--no-read`, `--no-write`, `--no-terminal` or `[capabilities]` turns one off | verified (tests) |
| E | The agent acts through its own process instead of asking the client | None: the agent runs as the user. The guide says so | accepted |
| E | The agent names a path outside the workspace | `Workspace::check`: absolute paths only, links and `..` resolved, compared by component, dangling links refused; also for a command's directory | verified (Linux tests), unverified (macOS, Windows) |
| T | A path is changed between the check and the use | The resolved path is checked again after the answer and must still be itself, and a file's content must be what was reviewed (0.1.2). A swap in the moment after that check is followed, and hard links are not detected | verified (tests); the rest accepted |
| E | The agent writes files that control execution (hooks, editor, agent and MCP settings) | Every write through Cornacai is reviewed, and listed names carry a warning, in permission prompts too (0.1.2). The list is one of names, so not complete | verified (tests) |
| S | A prompt does not show what will run | Commands, environment and the call's other input are shown, hidden characters revealed. A long prompt scrolls, its warnings and options stay on screen, and nothing can be allowed before its end was shown (0.1.2) | verified (tests) |
| S | A yes answers something else | The refusal has the focus, and a prompt takes no keys for half a second after it opens or is uncovered (0.1.2) | verified (tests) |
| I | The agent reads secrets in the workspace | Reads are shown in the conversation; names that usually hold secrets ask first (a list of names, so not complete) | verified (tests) |
| E | A command the agent runs does harm | Each `terminal/create` asks. An allowed command runs as the user with Cornacai's environment and is not confined; it has no access to the user's terminal, and only the direct child is killed | accepted |
| T | Agent text or command output drives the terminal or hides content | Control characters neutralised; hidden characters revealed in prompts, paths and diffs; output read as plain text | verified (tests) |
| I | Links or images in agent text fetch from an agent-chosen URL | Nothing is fetched; images are placeholders; only `http`, `https` and `mailto` stay links, with the target shown | verified (tests) |
| I | On Windows, a network path the agent names makes Cornacai contact its host | A share or device no root is on is refused before it is resolved (0.1.2) | verified (tests of the decision), unverified (a Windows run) |
| S | An agent claims to be another | Known by its launch command; the name it reports is only displayed | verified |
| E | A cloned repository chooses the agent, or steers it | Cornacai's configuration comes only from the user's directory and command line. The agent starts in the workspace and may load the repository's own settings; the guide says to look at them first | documented |
| D | A prompt or wait stalls the session | Requests run on their own threads (64 at most); a cancel answers the open permission requests | verified (tests) |
| D | An agent that stops reading stalls the client | Cancelling does not wait on the app's thread; shutdown and drop do not wait for a blocked write (0.1.2) | verified (tests) |
| D | The agent exhausts memory | Limits on messages (16 MiB in Cornacai, 64 MiB by default in rs-rich-acp), waiting updates (4 MiB), reads, command output and answers. Parsing can multiply a message's size about fifty times, and a conversation has no total limit | gap (low) |
| I | Another local user reads the session files | `sessions.jsonl` is 0600 in a 0700 directory on Unix; conversations are kept only on request; Windows relies on the profile directory | verified (Unix tests) |
| R | No record of what was approved | The conversation shows it; nothing is written to disk unless conversations are kept | gap (low) |
| E | A marketplace `agent` listing starts a malicious agent | Signed listing; a bare program name; nothing downloaded or installed; who published it, its tier and its command are shown. The agent runs as the user, so it is trust-only like a native plugin | verified |

**Gaps:**

- **Total memory** of a long conversation. **gap** (low).
- **An audit log** of what was approved, kept after the session. **gap**
  (low), as for Noctiluca's control socket.
- **Windows:** device names, alternate streams and short names in a path
  have not been tried on a Windows machine. **unverified**.

## 8. The log console (`rich console`)

Code: [`console.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-cli/src/console.rs)
in the CLI, and intuiTUIve's
[`log/console.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/crates/rich-intuituive/src/log/console.rs)
(the `tracing` plugin, 0.0.24, #815). An app run with `INTUITUIVE_CONSOLE`
sends its `tracing` events, and the inspector's trace (keys, focus,
signal writes), as JSON lines to a local socket where `rich console`
listens: a Unix domain socket, or on Windows (0.0.25) a named pipe, both
through rs-rich-ext's `local_socket`.

**Assets:** what the app logs (which may hold the user's data, and the keys
typed while the trace is on); the user's terminal, where the console
prints.

**Trust boundaries:** other local users and the socket; the app and the
console (the same user); the events' text and the terminal.

**Entry points:** connections to the socket and the lines they send; the
socket's path (`--socket`, `INTUITUIVE_CONSOLE`).

| | Threat | Mitigation | State |
|---|---|---|---|
| I, T | Another local user connects to the console, or the app connects to another user's console | The socket's directory must be the user's alone (made 0700 when missing; one others can enter or write is refused, never changed); the socket is made 0600 and checked right after the bind, inside that directory, so no one else can reach it before (the process-wide umask is left alone); the console drops a connection whose peer is another user, and the app refuses a path that is not a socket of its own user or a listener of another user (`SO_PEERCRED` on Linux and Android, `getpeereid` on macOS and the BSDs; the directory's mode elsewhere). On Windows the same rules through a named pipe: the directory made with a DACL granting the user's SID alone, the pipe's DACL granting the user alone (`O:<sid>D:P(A;;GA;;;<sid>)`), `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, an unguessable name in an address file only the user can read, and the app checking the pipe's owner (see the control socket's rows in [Noctiluca](#4-noctiluca-and-chrome)). Never a TCP port | verified (Linux tests: modes, refusals, the user's own peer; Windows tests: the DACLs and owners, the anonymous logon refused) |
| T | A path planted at the socket's place: a symbolic link, or a file the console would delete | A symbolic link at the path, or as the directory, is refused, by both sides; anything at the path but a stale socket of the user's is refused and left alone | verified |
| T | Event text drives the terminal | Every string of a record, field names included, has its control and bidirectional characters made visible before it is matched or shown (0.1.2); a line over 1 MiB is left out with a note | verified (tests: `records_are_cleaned_before_they_are_matched_and_shown`, `long_and_undecodable_lines_do_not_end_a_connection`) |
| D | A slow console stalls the app | Events go through a bounded queue on a thread of their own; a full queue drops them | documented |

**Gaps:**

- **Another user's peer** is refused by code that tests cannot reach
  without a second account; the decision itself is unit-tested. On
  Windows the anonymous logon's token stands in for another user: the
  pipe's DACL and the directory's refuse it. **verified (logic; Windows:
  anonymous logon)**, unverified (a live second user).

## The review checklist

For [stage 4](../plans/1.0.0.md#stage-4-hardening-01x). For each item:
check the threat against the code at the release candidate and its tests,
then fix it, add a test, or record the decision here (with the release
that decided it). A finding is reported and handled as
[`SECURITY.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/SECURITY.md)
says, not in a public issue.

### Plugins

- [ ] A `./rich.toml` (every table and profile) cannot load a plugin; test
      each of the `UNTRUSTED_*` keys.
- [x] Native plugins: the descriptor checks in `read_descriptor`, the
      panic guard in `export_dylib_plugin!`, and every host that enables
      `dylib-plugins` (0.1.2: the CLI alone).
- [ ] WASM: a module with any import is refused; memory, table, fuel and
      module-size limits each have a test that hits them; no host function
      can be reached.
- [x] WASM: load-time cost of the largest allowed module (0.1.2: lazy
      translation, 0.12 s for 16 MB).
- [ ] Decide on a per-render or per-process budget for plugin calls.
- [ ] Output sanitizing: every capability kind, with ESC, C1, OSC 8,
      OSC 52 and bidirectional controls in the fixture.
- [x] Links and click meta removed from markup and highlighter spans
      (`plugin_output_cannot_carry_a_hyperlink`).
- [x] Name rules and conflicts in `add_plugin`
      (`duplicate_ids_and_conflicting_names_are_refused_and_nothing_is_kept`).

### The marketplace and its signer

- [ ] Signature checks: wrong key id, revoked key, legacy `Ed`
      signatures, a moved signature (serial mismatch), bad trusted
      comments.
- [ ] Rollback, serial reuse and expiry, per trust root.
- [ ] Key rotation: planned, main replaced, backup replaced without main,
      a revoked key returning, generation order; withholding a generation
      (the revocation gap).
- [x] `marketplace.state.json`'s cached key chain is verified again from
      the root on load, and the install directory is made private
      (`the_state_file_cannot_add_a_trusted_key`,
      `directories_it_makes_are_private`).
- [ ] Install: size and hash before any write, the path rules, the atomic
      write, the WASM manifest comparison, every kind's maximum size.
- [ ] Load: every run checks the lockfile; micro packs read after the
      check.
- [ ] The signing workflow: actions pinned by commit, Python packages
      pinned by hash, `RS_RICH_CLI_REF` a commit written in the workflows
      (no variable override), the environment's required reviewer and
      branch rule, and the GitHub App's permissions.
- [ ] Listing checks: reserved names, tier and recommendation labels, and
      nothing run from a pull request (`main`'s scripts only).
- [x] A warning when the trust root is not the compiled-in one
      (`a_trust_root_that_is_not_the_official_one_is_said`).

### `rich serve` and rs-rich-web

- [ ] Token: entropy, constant-time comparison, required by the page and
      the upgrade; decide whether it moves out of the URL.
- [ ] Origin and `Host`: cross-site WebSocket hijacking and DNS rebinding,
      for loopback, specific and unspecified bind addresses, and with
      `--allow-origin`.
- [ ] CSP and framing headers on every page; no external loads.
- [ ] Limits: pending connections, request time, sessions, message and
      frame size, terminal size, output and input backpressure.
- [ ] Session processes: the hello secret, the kill on close and on server
      death (Unix and Windows), memory and CPU caps; the environment they
      inherit.
- [x] xterm.js's OSC handling in program mode: OSC 52 off
      (`a_program_cannot_write_the_clipboard`), OSC 8 links ask first
      (0.1.2).

### Noctiluca and Chrome

- [ ] Every string from a page goes through `clean` before the terminal,
      including dialog text, download names and bookmarks.
- [x] Sandbox and DevTools switch filters
      (`every_spelling_of_a_sandbox_switch_is_dropped`,
      `a_devtools_switch_of_the_callers_is_dropped`).
- [x] An allow-list for other switches (0.1.0, #959: `ALLOWED_SWITCHES`,
      `unchecked_args`).
- [ ] The DevTools pipe on Unix; the Windows port's exposure.
- [ ] Profiles: mode 700, removal on every exit path, kept profiles opt-in.
- [ ] Downloads denied; the quarantine design before it is wired in.
- [x] Password fields never read
      (`a_password_value_never_enters_the_model`).
- [ ] Navigation to `file://`, `chrome://` and `javascript:` from a page.
- [ ] The control socket (#816), `--read-only`, and prompt injection
      through page text, once it lands.
- [ ] `--ssh`: the host never read as an option, the tunnel on loopback
      only, the port's owner checked, no direct DNS, WebRTC or QUIC (the
      live test with Chrome), and the shared-machine gap.
- [x] `--ssh`: the tunnel's port drawn at random, not in the kernel's
      order (0.0.24, `random_port`); the relay that checks each
      connection's owner is still open.
- [ ] The terminal hosts' API client (#820): commands as words, tmux's
      quoting, methods only from `hello`, the socket's owner, and that
      `send_text` stays a user's action.
- [x] The terminal hosts' reply parser has a fuzz target
      (`terminal_host`: `host::parse_reply` and `host::panes_of`; 0.0.24).
- [ ] The pixel mouse (#819): pixel mode only with a known cell size, and
      `RICH_PIXEL_MOUSE=0` turns it off.

### The embed PTY host

- [x] No escape sequence from the child reaches the real terminal
      (`no_sequence_from_the_program_reaches_the_terminal`).
- [x] Cell text cannot carry control or invisible format characters
      (0.1.0, #959).
- [x] Pastes keep no escape sequence (0.1.0, #959).
- [ ] The child's process group is killed on drop; ConPTY on Windows.

### TLS and redirects

- [ ] Verification is on for every client; no `danger` configuration.
- [ ] Decide when the bundled-roots fallback applies.
- [ ] HTTPS-only redirects for the marketplace; the hop limits and the
      overall deadline.
- [ ] Decoded-size limits for every body.
- [ ] Decide on sanitizing `rich URL`'s content by default, and on a
      downgrade warning.

### ACP agents

- [x] Capabilities: rs-rich-acp offers none by default and refuses one not
      offered before the app sees it
      (`capabilities_not_offered_are_refused`).
- [x] Workspace confinement: absolute paths, symbolic links, `..`
      (`inside_outside_and_new_files`, `symlinks_out_are_refused`,
      `dangling_symlinks_are_refused`), and a path replaced during a review
      (0.1.2, `a_write_goes_where_it_was_reviewed_or_nowhere`).
- [x] Writes to hooks and settings ask, with a warning
      (`execution_controlling_files`, and 0.1.2's
      `a_change_to_what_runs_is_warned_of_among_many_files`).
- [x] Permission prompts show the full command and path, and mark the
      agent's words (0.1.2,
      `a_long_command_is_read_to_its_end_before_it_can_be_run`,
      `a_calls_input_is_shown_whatever_its_shape`).
- [x] Agent text sanitized; no fetches without the user
      (`links_in_an_answer_show_their_targets`).
- [x] Cancellation answers pending requests
      (`cancelling_answers_the_open_permission_request`), also when the
      agent does not read (0.1.2,
      `a_cancel_an_agent_does_not_read_does_not_hold_the_app`).
- [x] The marketplace's `agent` kind
      (`an_agent_is_found_by_kind_and_recorded_never_installed`).
- [ ] A Windows run of the workspace check: device names, streams, short
      names, network shares.

### The log console

- [x] The socket's directory the user's alone, made before the bind and
      refused (not changed) when others can use it; the socket made 0600
      in it right after the bind, the umask untouched (0.0.24, tests in
      `console.rs`).
- [x] The peer's user checked on both sides where the platform says
      (`SO_PEERCRED`, `getpeereid`); a symbolic link or a file at the path
      refused and left alone (0.0.24).
- [ ] A live test with a second user account, on Linux, macOS and
      Windows.
- [x] The Windows named pipe: its DACL (the user alone, protected, the
      user the owner), remote clients refused, a name taken first
      refused, the server's owner checked by the client, the anonymous
      logon refused (0.0.25, rs-rich-ext's `local_socket`, tests on the
      Windows CI job).

### Across surfaces

- [ ] Every parser of outside input has a fuzz target, and the four-week
      clean run of [fuzzing](fuzzing.md#the-four-week-clock) is met.
- [ ] An advisory check (`cargo audit` or `cargo deny`) runs in CI against
      the lockfiles; none does today.
- [ ] The mitigations marked **documented** or **unverified** above are
      read in the code and tested, and their state updated here.
