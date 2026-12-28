# Fuzzing

The `fuzz/` directory holds [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz)
targets for every parser in the repository that takes outside input. They
run every night in CI (`.github/workflows/fuzz.yml`). This
is the fuzzing item of the 1.0 plan's
[Stage 4](../plans/1.0.0.md#stage-4-hardening-01x), brought forward to
0.0.23 ([item 18](../plans/0.0.23.md)).

This is a different tool from the
[differential fuzzer](../parity.md#differential-fuzzing). That one checks that
our output matches Python rich's. These targets check that no input makes a
parser panic, hang or run out of memory.

## The targets

`fuzz/` is its own workspace, with its own `Cargo.lock`, as `cargo fuzz init`
makes it, so the main workspace never builds it. Each target uses the
crates' public entry points. Rendering targets cut their input to 4 KiB and
draw on a console 1 to 160 columns wide, so a big input that is legitimately
slow is not reported as a timeout. Parse-only targets read up to 64 KiB. The
bounds are in `fuzz/src/lib.rs`.

| Target | Crate | What it feeds |
|---|---|---|
| `markup` | rs-rich | `Text::from_markup`, `markup::render`, `Style::parse`, then a render |
| `ansi` | rs-rich | `AnsiDecoder`, then a render |
| `markdown` | rs-rich | `Markdown::new`, then a render (no syntect) |
| `json` | rs-rich | `Json::new`, then a render |
| `dot` | rs-rich-diagram | the DOT parser, then the layout and drawing |
| `mermaid` | rs-rich-mermaid | the flowchart, sequence and ER parsers, then `Mermaid` drawn as text |
| `csv` | rs-rich-data | the sniffer, `CsvReader::read` and `source` (CSV and TSV), then type inference |
| `jsonl` | rs-rich-data | `jsonl::read` and `jsonl::source`, then type inference |
| `stylesheet` | rs-rich-intuituive | `Stylesheet::parse` |
| `intuituive_query` | rs-rich-intuituive | `query::parse` with a grammar of every field kind, then the query matched against a record |
| `intuituive_keymap` | rs-rich-intuituive | a keymap file, as `App::keymap_file` reads it, through `__private` |
| `intuituive_tar` | rs-rich-intuituive | a tar stream, plain or gzipped (the first byte picks), listed as a preview lists one (bounded), through `__private` |
| `intuituive_trash` | rs-rich-intuituive | a `.trashinfo` file, as the trash reads it, through `__private` |
| `intuituive_zip` | rs-rich-intuituive | a zip archive, listed as a preview lists one (`files::archive::entries_up_to`, bounded), from a file of the process's own |
| `intuituive_filetype` | rs-rich-intuituive | a file's first bytes, sniffed for its type (`files::filetype::mime_from_bytes`), then styled |
| `intuituive_wav` | rs-rich-intuituive | a WAV file (`audio::wav`), read to its end a buffer at a time, from a file of the process's own |
| `vt` | rs-rich-record | the VT emulator (`Terminal::process`, in chunks, at a size a tape may ask for), then its screen view (text, each row's cells, the cursor and modes) and snapshot |
| `tape` | rs-rich-record | the tape parser, then each `Mask` applied to, and each `Wait` pattern matched against, the input's text (a pattern past its backtracking limit is an error) |
| `web_input` | rs-rich-web | the input decoder (`input::decode`) |
| `web_frames` | rs-rich-web | WebSocket frames read as the server reads them (tungstenite, the server's limits), each message's input decoded |
| `marketplace_documents` | rs-rich-marketplace | a listing (then version resolution), a lockfile, a `keys-N.json`, a `minisign.pub`, a key id |
| `marketplace_signature` | rs-rich-marketplace | a `.minisig` file, against a real index and a key rotation |
| `marketplace_signed` | rs-rich-marketplace | an `index.json` and a `keys-N.json`, signed with the test keys so the parsers behind the signature check are reached |
| `marketplace_artifact` | rs-rich-marketplace | a micro pack's zip and `pack.json`, a theme file, a WASM header |
| `plugin_manifest` | rs-rich-plugin-api | the ABI's manifest text; one that parses must read back the same after `to_manifest` |
| `plugin_wasm` | rs-rich-ext | a WASM plugin loaded with the default limits (fuel cut to 5 million per call), each capability called |
| `terminal_host` | noctiluca | the terminal host client's reply parser (`host::parse_reply`), then a reply's panes (`host::panes_of`), through `__private` |
| `noctiluca_model` | noctiluca | a page's snapshot (`{"dom": …, "ax": …}`) read into the model (`model::build`, `build_source`), then its text, `--dump json` and `--dump ax`, and the control socket's snapshot at a width the input picks |
| `noctiluca_files` | noctiluca | `config.toml` (`Config::parse`, then the address bar on a word of it) or `bookmarks.toml` (the bookmarks reader, then each keyword expanded) |
| `noctiluca_control` | noctiluca | a control socket request line (`Request::parse`), its `open` address checked as the socket checks it, the reply made visible (`visible_json`), and `noctiluca action`'s words (`parse_action`) |
| `cornacai_files` | cornacai | `config.toml` (the configuration reader, its error or warnings) or `sessions.jsonl`, each line read and written back as a rewrite would, which must read again to itself; through `__private` |
| `cornacai_text` | cornacai | what an agent sends, made safe to show: its text cleaned and revealed, a diff line revealed, a printed line, a command's PTY output read as plain text, and its Markdown's links rewritten; no control or hidden character is left where the user reads it |
| `cli_files` | rs-rich-cli | the `rich` binary's `config.toml` (the config reader, every profile selected, unknown keys warned), `marketplace.state.json` read and written back as `rich plugin` rewrites it, which must read again to itself, text as every sanitized path shows it, with no control, bidirectional or invisible format character left, a command line through the shared tokenizer (idempotent, `--` ends it), and a string as the report envelope writes it (no DEL or C1, the same value); through `__private::testing` |
| `interact_keys` | rs-rich-interact | key names (`Key::parse`, then the canonical name read back), `keymap::try_keys` and `keymap::Overrides::parse` |
| `interact_dates` | rs-rich-interact | `dates::parse`, `parse_with` and `parse_date` against a fixed now, and the `FromStr` of `Date`, `Time` and `DateTime` |
| `interact_zone` | rs-rich-interact | `Zone::tzif` and `Zone::posix`, then offsets at moments across and beyond the years a `Date` holds |
| `micro_package` | rs-rich-micro | a `.richmicro` archive (a package or a pack) read with the default limits, then every image of what loads read back as drawing reads it |
| `micro_image` | rs-rich-micro | the image header reader (`image::sniff`), then a package image's decode under the package limits (`Pipeline::process_package_bytes`) |
| `micro_markup` | rs-rich-micro | `:micro:` markup before parsing (`render_markup`) and after (`expand`) over the built-in library, then drawn |
| `acp_route` | rs-rich-acp | lines from an agent through a connection's reader (small size and concurrency limits) to a client that answers at once; every request read must be answered once |
| `acp_schema` | rs-rich-acp | each typed message read from JSON, written back and shown (a terminal request's command line, a tool call built from an update) |
| `acp_workspace` | rs-rich-acp | `Workspace::check` on paths under a scratch root with a link out and a dangling link; an accepted path must lie under the root. `controls_execution` on the same |
| `acp_transcript` | rs-rich-acp | the transcript parser (`replay::Transcript::parse`), then a variable replaced |

Not reached, because they are crate-private: rs-rich-web's own message
parser (`parse_message`) and HTTP request-head reader, and
rs-rich-interact's termion input splitter (its unit tests feed it cut
sequences and an endless paste instead). `web_frames` reaches
only the input decoder behind them. A native (dylib) plugin's descriptor is
raw pointers and cannot be fuzzed this way.

Each target has a small seed corpus in `fuzz/seeds/<target>/`, taken from
the crates' test fixtures (golden markup and Markdown, DOT and tape files,
the CSV and JSONL fixtures, the example stylesheets, the listing examples,
the example WASM plugins). The first byte of a rendering target's input is a
parameter (the width, ASCII or box drawing), so its seeds start with one.
Only seeds are committed: the corpus a run grows stays in
`fuzz/corpus/`, which Git ignores, and in CI's cache.

## Running a target locally

cargo-fuzz needs a nightly toolchain. CI pins both:

```bash
rustup toolchain install nightly-2026-05-20
cargo install --locked cargo-fuzz --version 0.13.2

cargo +nightly-2026-05-20 fuzz list
cargo +nightly-2026-05-20 fuzz run markup fuzz/corpus/markup fuzz/seeds/markup -- -max_total_time=60
```

The first directory is where new inputs are written, the second is read
only. Without `-max_total_time` a run goes on until it finds something or
is stopped. Building every target with sanitizers takes about 2.5 GB in
`fuzz/target`.

## Triaging a finding

A failing run writes the input to `fuzz/artifacts/<target>/` (`crash-…`,
`timeout-…` or `oom-…`). In CI the job fails, the input is the
`fuzz-artifacts-<target>` artifact, and the job summary says how to
reproduce it.

1. **Reproduce it:** `cargo +nightly-2026-05-20 fuzz run <target>
   fuzz/artifacts/<target>/<file>` runs that one input and prints the panic
   and its backtrace.
2. **Shrink it:** `cargo +nightly-2026-05-20 fuzz tmin <target> <file>`.
3. **Decide where it belongs:**
   - A bug in our code: fix it with a regression test in the crate, with
     the shrunk input as a literal. In `crates/rich`, compare with Python
     rich at the pinned version first: the fix must keep parity, and the
     test says it was captured from rich 15.0.0.
   - A bug in a dependency (vt100, pulldown-cmark, tungstenite, wasmi, zip):
     report it upstream, and guard the call in our crate if that is cheap.
   - A slow input that is legitimate (a timeout on a large drawing): bound
     the work in the crate if a user could hit it. Do not lower the
     target's bounds to hide it.
4. **Record it** until it is fixed, in [Known findings](#known-findings)
   below, with the target, the input and the issue. A finding stays open
   until its fix is merged and the target runs clean on it.

Never weaken a target to make a finding go away.

## The four-week clock

The [1.0 exit criteria](../plans/1.0.0.md#exit-criteria-for-100) ask that the
fuzz targets have "run in nightly CI for at least four weeks without an open
finding". The clock starts with the first scheduled run of `fuzz.yml` on
`main` after the pull request that brings it in merges, expected the night
of the merge (the schedule is 01:43 UTC). Record that date here when it
happens:

- **Before it landed** (2026-10-26, locally, nightly-2026-05-20 and
  cargo-fuzz 0.13.2): every target ran 60 seconds, which found the three
  bugs below, then 120 seconds each after the fixes, clean.
- **First nightly run:** 2026-10-28, on `main` at `2624ce5b`. Clean for
  six nights, to 2026-11-02.
- **Stopped:** 2026-11-03, by the `stylesheet` finding below (fixed the
  same day).
- **Started again:** 2026-11-04, the first clean night after that fix.
  Clean for 18 nights, to 2026-11-21.
- **Stopped:** 2026-11-22, by the `vt` finding below. It was found on one
  night only and was not recorded or fixed then: the nights from
  2026-11-23 to 2026-12-06 were green, but with a finding open, so they do
  not count.
- **Failing every night:** 2026-12-07 to 2026-12-19 (13 nights), by the
  `interact_dates`, `noctiluca_model` and `cli_files` findings below, in
  targets added on 2026-12-06 to 2026-12-08. Every finding below was fixed
  on 2026-12-20.
- **Before the fixes landed** (2026-12-20, locally, the pinned nightly
  and cargo-fuzz, CI's options): `interact_dates`, `noctiluca_model`,
  `cli_files` and `vt` each ran 12 minutes from their seeds, the inputs
  above among them, clean; `noctiluca_model` 15 minutes more.
- **Started again:** 2026-12-22, the first clean night after those fixes.
  Clean for 4 nights, to 2026-12-25.
- **Stopped:** 2026-12-26, by the `vt` finding of that night below (fixed
  2026-12-28). The night of 2026-12-27 was green, but with the finding
  open, so it does not count.
- **Starts again:** with the first clean scheduled run of `fuzz.yml` on
  `main` after that fix merges. Write the date here when it happens.
- **Earliest the criterion can be met:** four weeks (28 nights) after that
  date, with no open finding below: 2027-01-26 if the clock starts on
  2026-12-29. A new finding restarts the clock once it is fixed.

A red night is read the same day (the job's log has the panic and the
input, and the input is an artifact for 30 days) and recorded below, even
when the next night is green: the fuzzer does not find the same input
every night, and a finding nobody recorded is still open.

## Known findings

None open.

Fixed after the targets landed, with a regression test in its crate:

- `vt` (2026-12-26, one night; fixed 2026-12-28): a panic in vt100 0.16
  (`screen.rs`, an `unwrap` in `Screen::text`) on U+17D8, the one
  character that is three cells wide, on a two-column screen. Two causes
  in rs-rich-record's `emulator.rs`. A character wider than the whole
  screen went to vt100, which cannot place it: `?` now stands for it.
  And after an invalid byte, the bytes that followed went to vt100
  unread, so a character among them was not measured, a grapheme cluster
  was not joined and an escape was not seen: the byte after an invalid
  one is now read as any other. Tests:
  `a_character_wider_than_the_screen_is_a_question_mark` and
  `a_byte_after_an_invalid_one_is_read`. Seed:
  `fuzz/seeds/vt/crash-2026-12-26-u17d8`.
- `interact_dates` (2026-12-07 to 2026-12-19, every night; fixed
  2026-12-20): a panic, `attempt to multiply with overflow`, on a
  duration in years or quarters whose count times 12 or 3 is past an
  `i64` (`7777777777775775771y`). rs-rich-interact's `dates::parse`
  multiplied before it checked (`other` in `dates.rs`); a build without
  overflow checks wrapped instead and gave a wrong date. Every step of a
  duration is now checked, and one that leaves the years a `Date` holds
  (1 to 9999) is a `DateError`, as unknown text is: before, `20000y` gave
  the year 22026, which `Date` does not promise to hold or print. Tests:
  `a_duration_too_long_is_not_a_date` and
  `a_duration_stays_within_the_years_a_date_holds`. The 13 inputs are
  seeds, `fuzz/seeds/interact_dates/crash-<date>-<hash>`.
- `noctiluca_model` (2026-12-07 to 2026-12-19, every night; fixed
  2026-12-20): a panic, `index out of bounds: the len is 0 but the index
  is 0`, on a snapshot with no nodes: JSON that is not a snapshot (`0`),
  or one whose `documents` key is damaged. Noctiluca's model read node
  0's box for the viewport's height before it looked whether there was a
  node 0 (`Dom::parse` in `model.rs`). The lookups by node (`style`,
  `rect`, `scroll`) now answer "none" for a node the snapshot does not
  have, and such a snapshot is an empty page. Test:
  `a_snapshot_with_no_nodes_is_an_empty_page`. The 12 distinct inputs are
  seeds, `fuzz/seeds/noctiluca_model/crash-<date>-<hash>`.
- `noctiluca_model` (2026-12-20, found locally within ten minutes once
  the finding above was fixed, which had hidden it; fixed the same day):
  a panic, `index out of bounds: the len is 19 but the index is 21`, on a
  node whose `parentIndex` is past the nodes. The walks up the tree (a
  control's form, a clipping ancestor) followed a parent index as it was
  written. The model now reads a parent that is not before its child (a
  later node, itself, one the snapshot does not have) as no parent, once,
  where the snapshot is read, so every walk up ends inside the nodes
  there are. Chrome writes a parent before its children, so a real
  snapshot reads as it did. Test:
  `a_parent_that_is_not_before_its_child_is_no_parent`. Seed:
  `fuzz/seeds/noctiluca_model/crash-2026-12-20-0ec220dd`.
- `cli_files` (2026-12-15 and 2026-12-19; fixed 2026-12-20): the target's
  own assertion, that the tokenizer leaves what follows the first `--`
  as it was. **The assertion was wrong, and so was a shortcut in the
  tokenizer.** A `--` right after an option that takes a value is that
  option's value (`--head --`, `--jobs --`): every parser takes the next
  word as the value whatever it is, and so does the tokenizer's loop, so
  it ends nothing and `--width=3` after it is still split. The target now
  makes its claim only where the first `--` cannot be a value (it is the
  first word, or the word before it does not start with `-`). That is
  the one place in this list where a target changed, because what it
  asserted is not what the CLI promises. The finding also showed a real
  inconsistency: the tokenizer's "nothing to do" shortcut looked for an
  `=` only before the first `--`, so `--head -- --width=3` was left alone
  while `--title=x --head -- --width=3` was split. The shortcut now looks
  at every word (rs-rich-cli, `cli_args.rs`). Test:
  `a_double_dash_that_is_a_value_ends_nothing`. Seeds:
  `fuzz/seeds/cli_files/crash-2026-12-15-cd82e9a5` and
  `crash-2026-12-19-45eb266e`.
- `vt` (2026-11-22, one night; fixed 2026-12-20): a panic, `attempt to
  add with overflow`, on a sixel colour in HLS whose hue has more digits
  than a `u32` holds (the parameter saturates, then 240 was added).
  rs-rich-record's `hls` in `graphics.rs` now reduces the hue to 0 to 359
  first; every hue that did not overflow gives the colour it gave. Test:
  `sixel_hls_hue_of_any_size_wraps`. Seed:
  `fuzz/seeds/vt/crash-2026-11-22-ed2220d7`.
- `stylesheet` (2026-11-03, 0.0.25): a timeout, 12 seconds and 1.4 GB on
  921 bytes of nested `&` and `,` lists. intuiTUIve's parser read each
  nested rule with each of its parent's selectors, and replaced each `&`
  with the parent's text, so selectors grew exponentially with nesting
  (`flatten` and its caller in `sheet.rs`). Nesting is now at most 32
  deep and the text it and variables expand to at most four times the
  stylesheet (or 64 KiB), past which it does not parse; a body is read in
  one pass. The input is `tests/fixtures/fuzz/stylesheet-timeout.css`
  (rs-rich-intuituive's `stylesheet_bounds` tests) and a seed,
  `fuzz/seeds/stylesheet/timeout-2026-11-03.tcss`.

Fixed while the targets were written (0.0.23), each with a regression
test in its crate:

- `ansi`: `AnsiDecoder` panicked on a multi-byte character after a
  charset-select escape (`ESC (`), slicing inside the character. It now
  skips one character, as upstream does (rs-rich, `ansi.rs`, with a test
  captured from rich 15.0.0).
- `plugin_wasm`: a plugin that loops over `memory.grow` with a register
  operand overflowed the host's stack and aborted the process, in an
  optimised build only. wasmi 2.0.0's tail-call dispatch grew the stack on
  every instruction there. rs-rich-ext now builds wasmi with its portable
  (loop) dispatch, which is slower but cannot do that. The test fails
  without the fix only under `cargo test --release`: a debug build always
  used the portable dispatch. So CI's `wasm-plugins-release` job runs
  rs-rich-ext's `wasm_plugins` tests, and the CLI's tests that load WASM
  plugins (`plugin_marketplace`, `official_artifacts`, `plugins`), with
  `--release` on every pull request.
- `plugin_wasm`: wasmi 2.0.0 divided by zero (a panic) on a code section
  that declares no functions but holds bytes. rs-rich-ext now validates a
  module with wasmparser (the parser wasmi uses, at its version) first,
  which refuses that section.

Recorded, not a finding of our code:

- vt100 0.16 panics on a resize that cuts a wide character at the right
  edge. rs-rich-record catches the panic and reports it as an error
  (tested by `a_vt100_panic_is_an_error`), and rs-rich-embed starts a
  blank screen. The `vt` target therefore does not resize. vt100 0.18.1
  does not panic there, but rs-rich-record's public `From<vt100::Color>` for
  `ScreenColor` names vt100's type, so taking a later vt100 is a breaking
  change. (It also panics on a wide character in a one-column screen,
  which rs-rich-record no longer sends it.)

The two wasmi bugs are worth reporting upstream; neither is reported yet.
