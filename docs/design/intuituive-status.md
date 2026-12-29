# intuiTUIve demo loop: where things stand

Status: handoff note, updated when a session ends mid-round. The loop and its
rules are in [the demo gaps](intuituive-demo-gaps.md).

## Where things stand (2026-12-28, 0.1.2 in release)

- **0.1.2 is in release.** The release pull request, on
  `claude/release-0.1.2`, changes no version (every package was at 0.1.2
  already) and adds [the release notes](../releases/0.1.2.md) and the
  CHANGELOG's heading. In it: the security review's fixes (#1069 to #1074), the
  fuzz finding of 2026-12-26 (#1067), blank pages (#1068, #1075), Noctiluca's
  real-site rounds (#1044, #1046, #1047, #1049, #1050) and Cornacai for a host
  program (#1052, #1053). Releases run on rab v2.4.7 (#1078).
- **Before the tag**, for the maintainer: Required reviewers on the `release`
  environment, without which Actions → start release tags with no approval;
  then the go-ahead.
- **The fuzz clock** started on 2026-12-29 and can end on 2027-01-26 at the
  earliest ([the fuzzing design](fuzzing.md#the-four-week-clock)).
- **After the release:** the publication notes, 0.1.2's line in `docs-versions.toml`,
  and the commit that opens the next versions. The rest of stage 4 is listed in
  [the plan](../plans/1.0.0.md#stage-4-hardening-01x).

## Where things stood (2026-12-22, 0.1.2 open)

- **The 0.1.2 versions are open**: every package at 0.1.2, with `rs-rich`
  0.1.2 on PyPI, in the commit after 0.1.1's publication notes; 0.1.1's
  docs are built from `0e4fd80a` (#1039's merge), the line
  `docs-versions.toml` now names. 0.1.2 is compatible with 0.1.1: a
  breaking change does not merge for it. A change to a package that was
  released in 0.1.1 can merge again (the release rehearsal refused it
  while the packages were still at 0.1.1).
- **Next: 0.1.2, stage 4's hardening**, about 13 January 2027
  ([the plan to 1.0.0](../plans/1.0.0.md), stage 4), with the Cornacai
  run with a real agent and 0.1.1's known limits carried to it; the date
  of the fuzz clock in [the fuzzing design](fuzzing.md#the-four-week-clock)
  once a night is clean. Then `1.0.0-rc.1` about 20 January and 1.0.0
  about 3 February 2027.

## Where things stood (2026-12-22, after the publication)

- **0.1.1 is published** (21 crates and `rs-rich` 0.1.1 on PyPI from
  `main` at `0865a1fd`, #1038's merge, `release-0.1.1`, by run 116 on
  rab v2.4.5, 23:52 on 2026-12-21 to 02:43 on 2026-12-22; see the
  [0.1.1 release notes](../releases/0.1.1.md#publication)). Two earlier
  runs published nothing: the first tag's (on `ca1e1f7e`) stopped in its
  `semver` job, which did not install libdav1d and ALSA (#1036), and a
  re-run was cancelled during the builds to take #1038 (a slowdown on very
  long pages from #1033). The tags were then moved to `0865a1fd`.
  `api/semver-breaks.toml` has no entries to remove.
- **Checks:** Noctiluca's real-site checklist was walked, from a cloud
  machine and on the maintainer's own; the own-machine walk found
  YouTube's video very pixelated. The Cornacai run with a real agent was
  not recorded. On Windows, a clone inside OneDrive (Files On-Demand)
  failed to build with "the cloud operation timed out" errors; the
  [Cornacai guide](../guide/cornacai.md#install-and-start) says to clone
  outside it.
- **Carried to 0.1.2:** the Cornacai run with a real agent, and 0.1.1's
  [known limits](../releases/0.1.1.md#known-limits) (YouTube's pixelated
  video among them).
- **Next:** 0.1.1's line in `docs-versions.toml` (added with these notes,
  filled in by the commit that opens the next versions), the date of the
  fuzz clock in [the fuzzing design](fuzzing.md#the-four-week-clock) once
  a night is clean, and the commit that opens 0.1.2 (stage 4's
  hardening, about 13 January 2027). Then `1.0.0-rc.1` about 20 January
  and 1.0.0 about 3 February 2027.

## Where things stood (2026-12-21)

- **0.1.1 is in release.** Every item of
  [the overhaul](../plans/1.0.0.md#the-flagship-apps-overhaul-011) is
  merged: Tide (#1019), both apps on the theme (#1024), Cornacai's audit
  (#1017), and Noctiluca's projection, pixels, tabs, interaction and look
  faults (#1018, #1020 to #1022, #1025 to #1027, #1029); four tests that
  failed under load fixed (#1028). The release PR, on
  `claude/release-0.1.1`, changes no version (all 21 crates and `rs-rich`
  on PyPI were at 0.1.1 already) and adds
  [the release notes](../releases/0.1.1.md), the CHANGELOG's heading, the
  plan's items marked, and 0.1.2's new item (Noctiluca checked against
  real sites in CI).
- **`main` is red** since 2026-12-21: macOS (Cornacai's
  `a_long_conversation_shows_its_end` timed out) and the nightly fuzz
  (`noctiluca_model`, an overflow at `noctiluca/src/layout.rs`). Both are
  fixed on `claude/main-ci-red`, which should merge before the tag; the
  release PR's CI may show the same macOS failure until it does.
- **Before the tag**, for the maintainer: walk Noctiluca's real-site
  checklist on their own machine (the cloud walk of 2026-12-20 could not
  reach a video watch page) and make the Cornacai run with a real agent;
  both are open sections in the notes. CI on the release PR, and its line
  in the notes' "Release test".
- **After the merge:** `python3 .github/rab/scripts/release.py tag` on
  `main`, with the maintainer's go-ahead; then the publication notes,
  0.1.1's line in `docs-versions.toml`, the date of the fuzz clock in
  [the fuzzing design](fuzzing.md#the-four-week-clock) once a night is
  clean, and the commit that opens the next versions (0.1.2, stage 4's
  hardening, about 13 January 2027).

## Where things stood (2026-12-20)

- **0.1.0 is published** (21 crates and `rs-rich` 0.1.0 on PyPI from
  `main` at `778433b1`, `release-0.1.0`, on 2026-12-09, by one run on
  rab v2.4.5; see the [0.1.0 release notes](../releases/0.1.0.md#publication)).
  Its `api/semver-breaks.toml` entries are spent and removed.
- **The 0.1.1 versions are open**: every package at 0.1.1, with `rs-rich`
  0.1.1 on PyPI. 0.1.1 is compatible with 0.1.0: a breaking change does
  not merge for it.
- **Not done for 0.1.0, carried to 0.1.1's checks:** the walk of
  Noctiluca's real-site checklist, and the Cornacai run with a real agent
  (not recorded for 0.0.26 to 0.1.0).
- **Next: 0.1.1, the overhaul of Noctiluca and Cornacai**, about
  6 January 2027 ([the plan to 1.0.0](../plans/1.0.0.md#the-flagship-apps-overhaul-011);
  the maintainer's decision of 2026-12-20, which moved the dates): a
  default intuiTUIve design language and theme, both apps on the theme
  system, Noctiluca's render defects fixed against real sites. Then
  0.1.2, stage 4's hardening, about 13 January; `1.0.0-rc.1` about
  20 January; 1.0.0 about 3 February 2027.
- **Seen while writing these notes:** the `nightly fuzzing` workflow has
  failed on `main` every night since 2026-12-07, before the release and
  after it (the `noctiluca_model`, `interact_dates` and, some nights,
  `cli_files` targets). Not looked into here.

## Where things stood (2026-12-09)

- **0.1.0's API review is done** (#949 to #967 merged and closed, tracked
  in #968; [the plan to 1.0.0](../plans/1.0.0.md), stage 3).
- **0.1.0 is in release.** The release PR, on `claude/release-0.1.0`,
  keeps every package at 0.1.0 (already open since 0.0.28's publication)
  and adds [the release notes](../releases/0.1.0.md), the CHANGELOG's
  heading and stage 3 marked done.
- **Before the tag**, for the maintainer: walk Noctiluca's real-site
  checklist and record it in the notes, and the Cornacai run with a real
  agent (both open in the notes).
- **After the merge:** `python3 .github/rab/scripts/release.py tag` on
  `main`, with the maintainer's go-ahead; then the publication notes, 0.1.0's
  line in `docs-versions.toml`, the spent `api/semver-breaks.toml` entries
  removed, and the commit that opens the next versions. Then 0.1.1
  (stage 4) and `1.0.0-rc.1` about 23 December.

## Where things stood (2026-12-04)

- **0.0.28 is published** (21 crates and `rs-rich` 0.0.16 on PyPI from
  `main` at `d0d212cc`, `release-0.0.28`, on 2026-12-03, by one run on
  rab v2.4.4; see the [0.0.28 release notes](../releases/0.0.28.md#publication)).
- **The 0.1.0 versions are open**: every package at 0.1.0, with `rs-rich`
  0.1.0 on PyPI ([the plan to 1.0.0](../plans/1.0.0.md), stage 3).
- **Next: 0.1.0's API review**, about 16 December (decision 16, re-dated
  2026-12-04): one crate per pull request, starting with rs-rich,
  rs-rich-plugin-api, rs-rich-macros and rs-rich-ext. New features in the
  stable set's crates are held meanwhile; fixes and the 0.x crates
  continue. Then 0.1.1 and `1.0.0-rc.1` about 23 December, 1.0.0 about
  6 January 2027. Still waiting: the Cornacai run with a real agent (not
  recorded for 0.0.26 to 0.0.28).

## Where things stood (2026-12-02)

- **0.0.28 is in release**, a point release before 0.1.0 as 0.0.26 and
  0.0.27 were, chosen by the maintainer for what merged after 0.0.27
  (including #935, the Trim CI pin). The release PR, on
  `claude/release-0.0.28`, sets every package back from 0.1.0 to its
  0.0.27 version plus one patch (core 0.0.18 to CLI 0.0.28, `rs-rich`
  0.0.16 on PyPI) and adds [the release notes](../releases/0.0.28.md).
- **After the merge:** `python3 .github/rab/scripts/release.py tag` on
  `main`, with the maintainer's go-ahead; then the publication notes and
  the commit that opens 0.1.0 again (adding 0.0.28's line to
  `docs-versions.toml`); then 0.1.0's API review.

## Where things stood (2026-12-01)

- **Cornacai's next round is on `claude/cornacai-next`** (not merged; no
  PR opened):
  - the two Windows-only test failures seen on #910: `@src/main.rs.` was
    a real fault (Windows drops a trailing dot), the npm shim test
    compared paths as strings. Checked on Linux and by `cargo check
    --target x86_64-pc-windows-gnu`; **not yet run on Windows**.
  - #869: a replaceable connection with runtime numbers, turn states
    (cancelling, stalled after `[turn] cancel_grace`), every tab told when
    the agent goes, Ctrl+R restart restoring tabs by `session/load` or a
    new session, stale prompts invalidated. rs-rich-acp gained
    `Client::disconnected`, `exit_status`, control timeouts and the
    replay's `close` steps; the fake agent's output now stays open after
    its last step.
  - #871: the transcript on `scroll_virtual` (no 4000-row cap; per-tab
    place), the new-entries line and Alt+L, F3 activity, F4 inspector;
    intuiTUIve gained `Node::reveal_item`.
  - #870: Alt+Q queue, F5 to edit it, paused on anything but `end_turn`.
- **Wants a real agent:** a stalled cancel and a restart against
  `claude-agent-acp` (does it answer `session/cancel`, and does
  `session/load` after a restart replay what the tab already shows?),
  and the queue across real turns. **Wants Windows:** the two fixed
  tests, and the agent's exit code in the disconnection notice.
- **Not done:** a tape of the recovery, activity and queue screens (the
  Cornacai tape was re-recorded for the changed screens only).
- **Noctiluca's projection, on branch `claude/noctiluca-projection`**
  (pushed, no PR yet; the live-log work, #889/#891/#892, is on
  `claude/noctiluca-live-log`, another session's):
  - **#880:** BBC's wrapped time labels, Wikipedia's header and MDN's
    header at 80 columns: a one-line text wider than its box moves what
    follows it on its line, and a line too long for its row moves left
    into free cells or flows onto the next row in Chrome's order.
  - **#786:** a sticky sidebar's text wraps in the sidebar; MDN read at
    seven scroll positions has no run over two blank rows beside it.
  - **CodeMirror:** an editable box keeps its lines (one block each) and
    is drawn as them; a grid item that spans the grid keeps its own row.
  - Tests on saved fixtures (`reflow.html`, `editor.html`, a built page);
    the Chrome-backed live suite passes.
- **Left:** a code editor's line numbers drift from its lines on MDN at
  120 columns (Chrome's 1.24-row spacing) and sit a row above them at 80;
  #879 (page dialogs) was not taken up: the Speedtest dialog could not be
  reached from the container. MDN's parameter lists (`callbackFn` under
  `Parameters`, `index` and its text) read out of order at 120 columns,
  seen in passing, not yet filed. The real sites want a look by hand.

## Where things stood (2026-11-19)

- **0.1.0's first work is in one PR** (branch
  `claude/next-priority-items-3c5p8e`, merging `-wip-integ010`, itself
  `-wip-components` and `-wip-cornacai-ux`, and `-wip-livepause`):
  - **Noctiluca:** busy live pages no longer pause their video (no gap
    over 0.44 s in three runs on a busy Twitch channel, against gaps of
    1.4 to 2 s; [the readings](noctiluca-youtube-perf.md)); blank rows
    beside a sticky sidebar collapse (#786, one 5-row run left on MDN);
    two of #880's reflow defects.
  - **intuiTUIve:** #906 (tag input wraps and edits, `Node::dock`, toast
    buttons by Alt+number), #904 `color_picker`, #903 chart nodes (`viz`),
    #905 `board`.
  - **Cornacai:** #907 (intuiTUIve's `tabs` and `key_hints`, a keymap in
    `cornacai/keys.toml`); permission prompts that say what will happen
    and why; changes accepted or rejected as a diff; modes by name, with
    Shift+Tab and Alt+M.
- **Cornacai with a real agent, recorded (2026-11-18):** the maintainer
  ran it on Windows with `claude-agent-acp`: signed in, chatted (answers
  streamed), and the agent proposed and began a small change, with its
  tool calls shown. The run found what the Cornacai items above fix: the
  prompts described the command, not the change and its reason; an
  edit's diff showed with nothing to accept or reject; plan mode could
  not be reached. Those fixes are tested on replays only: they want the
  same run again. The agent's change became #910 (the write guard reads
  names as the file system does).
- **Left for 0.1.0:** the API review itself; #880's other defects (BBC's
  wrapped time labels, Wikipedia's header, MDN at 80 columns) and
  CodeMirror examples as one line (both taken up on 2026-12-01, above);
  two Cornacai tests and three clippy 1.95 lints that fail on Windows
  only (seen on #910).

## Where things stood (2026-11-18)

- **0.0.27 is published** (21 crates and `rs-rich` 0.0.15 on PyPI from
  `main` at `e7fc3d73`, `release-0.0.27`, on 2026-11-18, by one run on rab
  v2.1.2; see the [0.0.27 release notes](../releases/0.0.27.md#publication)).
  Its real-site check found and fixed #890 (a live stream's overlay frame
  hid the video). `release.py tag` failed after pushing the tags, while it
  waited on the run; the run itself published everything.
- **The 0.1.0 versions are open**: every package at 0.1.0, with `rs-rich`
  0.1.0 on PyPI ([the plan to 1.0.0](../plans/1.0.0.md), stage 3).
- **Next: 0.1.0's API review.** Also waiting: CI's move to
  Ubuntu 26.04 (Playwright and the Python 3.9 job; CI is pinned to 24.04),
  the 1 to 2.5 s video pauses on busy live pages, and why `release.py tag`'s
  wait failed on Windows.

## Where things stood (2026-11-11)

- **0.0.26 is published** (21 crates and `rs-rich` 0.0.14 on PyPI from
  `main` at `e5422bf9`, `release-0.0.26`, on 2026-11-11, by one run on rab
  v2.1.2; see the [0.0.26 release notes](../releases/0.0.26.md#publication)).
  It is the first release whose PyPI upload went through rab: the
  maintainer added `release.yml` (environment `pypi`) as a trusted
  publisher on PyPI and re-ran `publish-pypi`. The old path
  (`RELEASES.toml`, `release_cohort.py`, `pypi-release.yml`) is retired
  after it; the maintainer removes `pypi-release.yml`'s trusted publisher
  from PyPI.
- **The 0.0.27 versions are open** (every package one patch up; 0.1.0's
  open after 0.0.27 is published).
- **Next: 0.0.27** ([the plan](../plans/0.0.27.md), with
  [the findings](noctiluca-0027-findings.md) on video jitter and flicker,
  Amazon and "the browser has gone"), a point release: #889 to #892, #884, a reader thread
  for readings, layout L2, L6 and L8, and the Cornacai run with a real
  agent; then 0.1.0's API review.

## Where things stood (2026-11-10)

- **0.0.26 is in release** ([the plan](../plans/0.0.26.md), one more
  release before 0.1.0, decision 15). #887 (the review fixes of #877, #878
  and #886, rab v2.1.1, the nightly parity fixes) and #888 (Noctiluca's
  video on changing pages, #883's iTerm2 gate passed 3 of 3, sound on by
  default, the parity oracle's pins) are merged. The release PR, on
  `claude/next-priority-items-3c5p8e`, sets every package back to its
  0.0.25 version plus one patch (core 0.0.16 to CLI 0.0.26, `rs-rich`
  0.0.14 on PyPI) and adds [the release notes](../releases/0.0.26.md),
  with the real-site check's results.
- **Before the tag:** one Cornacai run with a real agent, by the
  maintainer or with an agent's API key.
- **After the tag:** the publication notes, then the commit that opens
  0.1.0 again; then 0.0.27, with #889 to #892, #884, a reader thread for
  readings and layout L2, L6 and L8.

## Where things stood (2026-11-05)

- **0.0.25 is published** (21 crates from `main` at `b0bfdc4c` by one
  release run, `release-0.0.25`, on 2026-11-05, the first on rab v2.0.0;
  see the [0.0.25 release notes](../releases/0.0.25.md#publication)). The
  run's record is "partial": its `publish-pypi` failed (a Docker action
  nested in rab's composite action), so `rs-rich` 0.0.13 went to PyPI
  through the `pypi-release.yml` fallback, `python-v0.0.13`. rab v2.0.1
  (#853) uploads to PyPI itself. `docs-versions.toml` builds the 0.0.25
  docs from its publication notes.
- **The 0.1.0 versions are open** (every package at 0.1.0, stage 3 of
  [the plan to 1.0.0](../plans/1.0.0.md#stage-3-api-review-and-stability-tooling-010)),
  on `claude/next-priority-items-3c5p8e-wip-published025`, stacked on
  #853.
- **After the publication:** the marketplace lists the 0.0.25 crates
  (mermaid 0.0.11, dot 0.0.8, lumis 0.0.9) and moves `RS_RICH_CLI_REF` to
  release-0.0.25's commit (`b0bfdc4c`); `RELEASES.toml`, `pypi-release.yml` and
  `release_cohort.py` retire once a release has published PyPI through
  rab.
- **Next: 0.1.0's API review**, which takes what 0.0.25 moved on
  ([the plan](../plans/0.0.25.md#what-shipped-and-what-moves-on)).
- **Waiting on the maintainer:** Memo's reference pictures; lumis 0.17
  (its minimum Rust is 1.95); #791 (a residential network).

## Where things stood (2026-11-04)

- **0.0.25 was in release.** Wave 1 merged as #850 (rab v2.0.0, Cornacai
  phase 4, the rest of Textual parity, named pipes on Windows, the
  bookkeeping), after #847 (the stylesheet fuzz fix), #848 (the versions)
  and #849 (Noctiluca on real sites, second pass). The release PR, on
  `claude/next-priority-items-3c5p8e-wip-release025`, prepares it from
  `main` with [the release notes](../releases/0.0.25.md): the changelog's
  cohort heading, the plan's status and what moves to 0.1.0, the "New in"
  sections, the tapes checked with a release build.
- **Before the tag:** Noctiluca's real-site checklist walked by hand and one
  Cornacai run with a real agent, both noted in the release notes; then
  the maintainer tags with rab, `python3 .github/rab/scripts/release.py
  tag`, the first release on it.
- **After the tag:** the publication notes, the 0.0.25 docs' line in
  `docs-versions.toml`, the spent `api/semver-breaks.toml` entries
  removed, `RELEASES.toml`, `release_cohort.py` and `pypi-release.yml`
  retired once rab has published, the marketplace's crate versions, and
  then 0.1.0's API review ([the plan to 1.0.0](../plans/1.0.0.md)), which
  takes what 0.0.25 moved on ([the plan](../plans/0.0.25.md#what-shipped-and-what-moves-on)).
- **Waiting on the maintainer:** Memo's reference pictures; lumis 0.17
  (its minimum Rust is 1.95); #791 (a residential network).

## Where things stood (2026-11-03, night)

- **0.0.24 is published** (21 crates from `main` at `c2d65880` by one
  release run, `release-0.0.24`, on 2026-11-03, `rs-rich-acp` and
  `cornacai` for the first time; `rs-rich` 0.0.12 on PyPI,
  `python-v0.0.12`; see the [0.0.24 release notes](../releases/0.0.24.md)).
  The tags are on `c2d65880`, before the release PR (#844) merged;
  `docs-versions.toml` builds the 0.0.24 docs from its publication notes
  (`395b7b12`).
- **The 0.0.25 versions are open** (every package one patch past 0.0.24),
  in #848, after #847 (the stylesheet fuzz fix) merged.
- **After the publication:** the maintainer added Trusted Publishing
  entries for `rs-rich-acp` and `cornacai` and retired the signer's deploy
  key. rs-rich-marketplace#24 lists the 0.0.24 crates (mermaid 0.0.10,
  dot 0.0.7, lumis 0.0.8) and moves the default `RS_RICH_CLI_REF` to
  release-0.0.24's commit (`c2d65880`); `docs/marketplace-repo/` mirrors
  it.
- **0.0.25 is planned** ([the plan](../plans/0.0.25.md)): the last release
  before 0.1.0, released with rab (formerly release-kit) v2.0.0. Wave 1
  is its workstreams 1 to 5.
- **Wave 1, WS2 (Cornacai phase 4) is done** on `025-cornacai` (backup
  `claude/next-priority-items-3c5p8e-wip-cornacai4`): resume and the
  session store, sign-in, PTY agent terminals, the marketplace's `agent`
  kind. Left: the tapes' re-recording (the hints line gained Ctrl+O), and
  whether the marketplace may list an `agent` package before 0.0.24's
  `rich` is out of use ([the marketplace note](marketplace.md#changing-the-format)).

## Where things stood (2026-11-03, evening)

- **0.0.24 was tagged** (`release-0.0.24`, `python-v0.0.12`, on
  `c2d65880`) and publishing.

## Where things stood (2026-11-03)

- **0.0.24 is in release.** Every wave is merged (#828, #829, #830, #839,
  #841), with the Dependabot updates (#826, #827, #842) and three flaky
  test fixes (#843, #844). The release PR prepares the cohort from `main`
  with [the release notes](../releases/0.0.24.md); after it merges, the
  maintainer tags it with `python3 scripts/release_cohort.py tag`.
- **After the tag:** list the new crate versions in the marketplace with
  `add_crate_version.py`, move its `RS_RICH_CLI_REF` to `release-0.0.24`,
  and retire the signer's deploy key once the GitHub App has signed.
- **Waiting on the maintainer:** Memo's reference pictures; lumis 0.17
  (its minimum Rust is 1.95); one run of Cornacai with a real agent.

## Where things stood (2026-11-02)

- **Wave 0 is merged** (#828, the plan; #829, edition 2024).
- **Wave 1 is integrated** on `claude/next-priority-items-3c5p8e-wip-wave1`
  and goes up as one pull request: WS1 phases 1–2 (`docs/design/cornacai.md`,
  `rs-rich-acp`), WS2 (below), WS4 (`#[derive(Inspect)]`, `rich_inspect!`),
  WS5 (Noctiluca's fixes, opt-in AVIF), WS8 (the signer's GitHub App, in
  the mirror), WS9 (the threat model, `SECURITY.md`), WS12 (Zensical,
  modern design), and Noctiluca's mouse, 30 fps video, start page and
  lanternfish with the animated banner.
- **Next:** wave 2 (the plan's Order of work), once wave 1 merges.
- **Wave 2, W2a is done** on `claude/next-priority-items-3c5p8e-wip-w2a`:
  #799 `widgets::diff_view` (hunks, folds, decisions, `accepted_text`),
  #801 `Palette` and `Theme::from_palette`/`named` (Textual's 21 themes,
  shades checked against Textual 8.2.8), #806 user keymaps (`bind_id`,
  `App::keymap`, `keymap_file`, `cx.set_keymap`), #802 `Log::write`. Left
  for later: the Theme and Keys commands of the palette (#803, wave 3),
  the parity audit's rows, a tape of a review (no media recorded).
- **Wave 2b** (branch `024-w2b`, backup
  `claude/next-priority-items-3c5p8e-wip-w2b`): #807 maximize, #808 modes
  and screen results, #810 Pilot helpers, #809 screenshots (rs-rich-ext's
  `Screen::to_svg` too), #811 `list_of`, #813 the six small widgets and
  #815 the log console (`rich console` in the CLI) are done. #814 is in
  part: easings and `files::dir_tree` done; `freeze_rows` and
  `match_brackets`/`EditorTheme` left. Also left: `list_of_virtual` (#811's
  variant on `scroll_virtual`), the key panel's help sections (#813), and
  #815's Windows named pipe.
- **Wave 3a** (branch `024-w3a`, backup
  `claude/next-priority-items-3c5p8e-wip-w3a`): Cornacai (#794) phase 3
  and most of phase 4. The new `cornacai` crate (binary and library):
  sessions as tabs on one connection, streamed Markdown that follows the
  end, folded tool-call cards, permission prompts, writes reviewed as a
  diff hunk by hunk, commands asked about, `@` mentions as resource
  links, the shell pane on `PtyHost`, the guide page and a checked tape
  over a fake agent. rs-rich-acp's `replay` (the fake agent) is public;
  intuiTUIve core is unchanged. Left: the marketplace's `agent` kind (not
  a small change: a kind with no artifact, `requires.acp`, the schema,
  validator, client and CLI), resume and a session store, agent terminals
  on a PTY, "send to the agent" from the shell.
- **Wave 3b** (branch `024-w3b`, backup
  `claude/next-priority-items-3c5p8e-wip-w3b`): #803 palette providers
  (`Provider`, `Hit`, `HitSink` with background searches cancelled by the
  next query, `Themes`, `SystemCommands`, `App::provider`,
  `cx.palette_of`) and #805 the Markdown viewer (`markdown_viewer`,
  `MarkdownViewer`, `files::markdown_loader`) are done. #812 is in part:
  slice 1 (`>`, `*`, `&` nesting, `$var: value;`), slice 2 (structural,
  theme and focus pseudo-classes) and slice 3 (`margin`, `visibility`,
  `scrollbar-color`/`-background`) are done; left: `offset`, `opacity`,
  `tint`, `outline`, `hatch`, `keyline`, `layer`, `scrollbar-color-hover`
  and the scrollbar's size, `:inline`, and states that change layout.

- **Wave 3c** (branch `024-w3c`, backup
  `claude/next-priority-items-3c5p8e-wip-w3c`): Noctiluca's #816 and #818
  are done. #816: `rich_interact::control` (feature `control`, Unix only; `noctiluca::control::socket` since 0.1.0),
  `--control`/`--read-only`, `noctiluca ls`/`action`, `Ctrl+G`
  (`agent.send`) and the guide page "Scripts and coding agents". #818:
  `rich_art::tiles`, intuiTUIve's `tiles_of`, and the pixel view
  (`--pixels`, `Alt+X`) with its benchmark. Left: the Windows named pipe,
  CSS selectors as `click` targets, an action log, tapes for both, and the
  pixel view in a real Kitty and against live Chrome.

- **Wave 3d** (branch `024-w3d`, backup
  `claude/next-priority-items-3c5p8e-wip-w3d`): wave 2b's leftovers are
  done: `freeze_rows` (tables and lists), `match_brackets` and
  `EditorTheme` (#814), `list_of_virtual` (#811), the key panel's
  sections (#813); #815's console is Unix only for now (the Windows named
  pipe stays a follow-up). DIVERGENCES §51 to §53 record the CLI's three
  meaning differences. Hardening round: the console's socket, Noctiluca's
  tunnel port, and a `terminal_host` fuzz target (threat model §8).

## Where things stood (2026-11-01)

- **0.0.24 is planned** ([plan](../plans/0.0.24.md)), with the maintainer's
  calls of 2026-11-01: everything ready on the apps track, lumis 0.17
  waiting, edition 2024 first, and the docs moving to Zensical.
- **Wave 0 is in flight:** the plan's pull request (with the live Chrome
  test's fix), then edition 2024 in a pull request of its own. Waves 1 to 3
  branch from the 2024 tree.
- **Wave 1, WS2 (Cornacai's parity items) is done** on
  `claude/next-priority-items-3c5p8e-wip-ws2`: #798 `follow_end`, #804
  `collapsible_with` with a status and a summary, #800 the prompt editor
  (`grow`, `submit_on`, `complete_at`, `history`; `files::path_completer`
  in the plugin), #797 `markdown(doc)` and `MarkdownStream`. Left for a
  later round: a tape of a streamed answer (no media recorded), a
  `timedemo` measurement of 10 000 appends, and `scroll`'s viewport
  reporting its whole view as damaged when anything inside changes.
- **Waiting on the maintainer:**
  - approving the marketplace's signing run for the 0.0.23 listings;
  - moving `RS_RICH_CLI_REF` to `release-0.0.23`;
  - Memo's reference pictures.

## Where things stood (2026-10-27, evening)

- **0.0.23 is published** (19 crates from `main` at `2624ce5` by one
  release run, `release-0.0.23`, on 2026-10-27, every one through Trusted
  Publishing; `rs-rich` 0.0.11 on PyPI, `python-v0.0.11`; see the
  [0.0.23 release notes](../releases/0.0.23.md)). The release PR merged as
  #824.
- **The marketplace is live** since 2026-10-26 (index serial 1), with
  [its own site](https://buchochelliq-labs.github.io/rs-rich-marketplace/).
  Its follow-up: the 0.0.23 crates (mermaid 0.0.9, dot 0.0.6, lumis 0.0.7)
  listed with `add_crate_version.py`, and `RS_RICH_CLI_REF` moved to
  `release-0.0.23`, through a pull request there.
- **0.0.24 is next** ([plan](../plans/0.0.24.md)): the first of the two
  tracks to 0.0.28 set on 2026-10-27
  ([the 1.0 plan's decisions 9 to 14](../plans/1.0.0.md#decisions-for-the-maintainer)):
  Cornacai, Textual parity and Noctiluca's improvements; the stable set's
  preparation. Its versions are open (every package one patch past
  0.0.23).
- **Waiting on the maintainer:** Memo's reference pictures; lumis 0.17
  (its minimum Rust is 1.95), on
  `claude/next-priority-items-3c5p8e-wip-deps-023-lumis`.

## Where things stood (2026-10-25, evening)

- **0.0.22 is published** (19 crates from `main` at `6e8e82e` by one
  release run, `release-0.0.22`, on 2026-10-25; `rs-rich` 0.0.10 on PyPI,
  `python-v0.0.10`; see the [0.0.22 release notes](../releases/0.0.22.md)).
  The waves merged as #768 and #770, the release PR as #771.
- **The maintainer adds crates.io Trusted Publishing entries** for the two
  new crates, `rs-rich-marketplace` and `noctiluca`; their first versions
  went up with the environment's token.
- **0.0.23 is started** ([plan](../plans/0.0.23.md)): what 0.0.22 handed
  on, filled in now that 0.0.22 is tagged. Its versions are open (every
  package one patch past 0.0.22).

## Where things stood (2026-10-25, morning)

- **0.0.21 is published** (17 crates from `main` at `29084d4` by one
  release run, `release-0.0.21`, on 2026-10-21; `rs-rich` 0.0.9 on PyPI,
  `python-v0.0.9`; see the [0.0.21 release notes](../releases/0.0.21.md)).
  The second wave below merged as #764 and the release PR as #765.
- **0.0.22 is planned** ([plan](../plans/0.0.22.md), PR #767, tracker
  #766); its versions are open (every package one patch past 0.0.21;
  `rs-rich-marketplace` joins at 0.0.1 with its own branch).
- **Wave 1's six workstreams are done**, each on a backup branch,
  `claude/next-priority-items-3c5p8e-wip-{core,widgets,live,docs,mkt,rec}`,
  and are being integrated.
- **Next:** merge the six into one branch, run every gate on the merged
  tree, then the next wave of the [plan](../plans/0.0.22.md#workstreams).

## Where things stood (2026-10-20, evening)

- **0.0.20 is published** (17 crates from `56c6c97`; `rs-rich` 0.0.8 on
  PyPI).
- **0.0.21's first wave merged as #763:** round 7's bugs, the marketplace's
  listing format, the DevTools pipe on Unix, form controls, the log pane and
  `tracing`, new charts and QR codes, Huh-style forms and `rich spin`,
  effect presets, the icons and mascots, the `no_std` note.
- **The second wave is one branch, `claude/next-priority-items-3c5p8e`**
  (cut from main at `1683100`; built as `021-integ2`), with every gate run
  on the merged tree:
  - text editing (kill ring, search, wrap, Emacs and Vim presets);
  - the docs playground, tiers 1 to 3 (renderers, the CLI on WASI, apps);
  - `#[must_use]` on builders in every crate but the mirror, handle
    setters included;
  - for ODS: Markdown export, plain-text cells, the `sql` highlighter,
    core's `code` feature (Divergences #39), read-only getters on
    `Table`/`Panel`/`Rule`/`Markdown`, ext forwarding `code`;
  - Mermaid sequence and ER diagrams as text, line-end labels;
  - docs identity: Memo and Tui on the pages, 101 widget icons, intuiTUIve's
    hero and sub-site, rs-rich's own mark, icons and hero, the Python site;
  - Python bindings for all of the above (not the new intuiTUIve widgets);
  - the Doom review note (`docs/design/doom-review.md`, for later).
- **0.0.22 workstream 2 is on `claude/next-priority-items-3c5p8e-wip-ws2`**
  (worktree branch `022-ws2`), not yet merged. Part B covers the browser's
  controls C1 to C4: reactive labels, `CheckState`, keyed `SelectOption`s
  and a live action list. Part A covers round 7's shared gaps:
  `title_flush` and plain-text titles, `tree_table`, `min_size_with` and
  `min_size_forms`, and `focus_scope_reveal`. Still open from that gap row:
  directional-focus binding descriptions and `neighbour`'s ties.
- **Next:** drive that PR to merged. Then the plan's parity workstreams (3
  to 6) and the marketplace crate; the Doom review's follow-ups (a public
  custom-palette Sixel encoder; check the live image node; measure the
  style table on a long run; four adapter fixes); Python bindings for the
  new intuiTUIve widgets (asked for later); the 0.0.21 release test.
- **Open decisions:** the minisign keys, APNG as a default tape output,
  the text-box key rule, the filter benchmark in CI, the DevTools caller
  `--remote-debugging-*` switch, `fx`'s reduced-motion switch
  (`RICH_A11Y=motion`), whether `splash` sits behind `art`, and the
  getters' `get_` names (kept for now).

The sections below are the loop's history, kept as they were written.

## Done and on this branch

- Rounds 1–4: Yazi (`examples/files.rs`) and scope-tui (`examples/scope.rs`)
  rebuilt each round; round 4 added the runtime, widgets, files plugin,
  sound/charts and the `viz` plugin (meter, sparkline, spectrogram and bar
  spectrum views out of core).
- Round 5 core (`r5-core`, merged): autofocus through wrappers, help wrapping
  and `/` filter, scaled/modifier-blind/fall-through/hidden bindings,
  `Ctx::now`, played feeds with state, `Latest::wait_for`, `recent_of` /
  `recent_timed`, `falling`, Miller overlay, `marks_by`, `next_from`,
  `tabs_for_indexed`, `StatusSegment::when`, `facts` value styles,
  `cx.edit_text`, the `state` module, `FrecencyStore`, `Jobs::run_process`.
- Round 5 clones (round 1 of each; reports in [`gaps/`](https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/docs/design/gaps)): gitui
  (`git`), bottom (`top`), slumber (`http`), rata-tetris (`blocks`), csvlens
  (`csv`), diskonaut (`disk`), termusic (`music`), taskwarrior-tui (`tasks`,
  test `taskwarrior`), and a Doom-style raycaster (`raycast`). Sprites
  (`Sprite`, `stage`, `pixels`, sprite sheets, micro assets) merged. All ten clone suites pass on the merged branch; the
  gap note's "Round 5: nine new apps" section lists the shared gaps.

## In flight when this note was written

Each on its own local branch; pushed as a backup branch named
`claude/next-priority-items-3c5p8e-wip-<name>` where noted.

| Work | Branch | State |
|---|---|---|
| Round 5 plugins: files rebuilt on round-5 core, per-tab selection, Miller navigation, links, file picker, external previewers; one audio source type, `Pcm` errors, optional `stall_after`, tuner, `viz` persistence, audio output + player on a core `transport`, images from bytes, Kitty/Sixel | `r5-plugins` (wip-plugins) | merged (065f0f5) |
| Real Doom (GPL, separate repo) | [rs-rich-doom](https://github.com/buchochelliq-labs/rs-rich-doom) `claude/doom-frontend` (62008c2) | working: half/Braille/Kitty/Sixel/iTerm2 at 33–35 fps, SFX; not seen in a real Kitty/Sixel terminal yet; no PR |

## Next

1. Finish and merge the in-flight branches (check each one's commit
   message and status notes; run the gate in `scripts` style: fmt, clippy
   `--all-features`, the intuiTUIve/ext/interact/art tests, each clone's
   test with its features, the tapes check).
2. Round 6: the shared gaps of round 5 (panel titles and borders from
   state, `shown_when`/`size_with`, focus scopes, `keyed(key, build)`,
   reactive tables, keyed tree, input completion/history/command line,
   query language, timers with a handle, key repeat and releases, spatial
   focus, treemap layout, natural dates, `App::min_size`) and the bugs it
   found; then rebuild all eleven clones on them.
3. Release bumps owed on main once the 0.0.19 cohort is out: web, data and
   cli changed since 2fc9772.

All three done: the branches merged, round 6 ran (below), and the bumps
went into the 0.0.20 cohort.

## Round 6 (fix round)

Brief: `/home/user/apps/R6BRIEF.md` in the session (its rules: regression
test first, generic core, stay in your area).

| Agent | Branch | Area | State |
|---|---|---|---|
| A | `r6-render` | style table compaction, Fx interning, `put_rgb` pixel cells, `DrawCx::rect()` | merged |
| B | `r6-input` | input drained per frame, start-up keys, Shift+arrows, `Driver::send`; key state and releases, every key, DAS/ARR repeat, `Timer` handles, `fixed_step`, `max_fps`, stats | merged |
| C | `r6-react` | `.auto()` switches, layers that composite, `keep_last`, titles/borders from state, `shown_when`/`size_with`, focus scopes and direction, `keyed`, treemap, `App::min_size`, fitted text, `key_hints_with`, whole-app help | merged; layers then made single-pass (05305b7: each layer draws once per change, no second pass) |
| D | `r6-tables` | reactive tables and columns, markers, keyed cursor, offset across, widths and priorities, row heights, keyed/lazy trees, list ranges, `TableSource` and `view_of` | merged |
| E | `r6-inputs` | completion, history, command line, query language, natural dates, calendar options | merged (e4bc67c; full gate green) |
| F | `r6-parity` | `Text.markup` port with goldens; template manifest | merged |
| G | `r6-record` | rich-record graphics capture, every frame at a set fps, held keys, APNG; raycaster and Doom videos | merged; Doom videos on rs-rich-doom `claude/doom-frontend` (114c39a) |

Found by G for the rebuild: the raycaster's Kitty mode draws its image
under cells with the root's background, so nothing shows (give the view the
default background, or place at z below -2^30); its held arrow keys count as
held only after a release was seen.

## Round 7: the clones rebuilt on round 6

Brief: `/home/user/apps/R7BRIEF.md` in the session (clones use components only; no library edits;
each clone's gap report gets a "Round 2" section). From e4bc67c:

| Agent | Branch | Clones | State |
|---|---|---|---|
| A | `r7-a` | git, tasks (taskwarrior), http | merged |
| B | `r7-b` | disk, top, csv | merged |
| C | `r7-c` | blocks, raycast (with its Kitty-mode and held-key fixes), music | merged |

Merged, and folded into the gap note's "Round 7" section (bugs, csv's filter
regression, shared gaps). The PR is rs-rich-cli #757; rs-rich-doom #1 is
merged. Core went to 0.0.10 with its published dependents (d35d906), since
the `Text.markup` port changed a published file.

Next: the round 7 gaps (round 8 of the loop): the four bugs first, then the
shared gaps, then rebuild again. rs-rich-doom is pinned to
866b897 (before round 6); moving it onto pixel cells, held keys, `fixed_step` and stats is open.
The [0.0.21 plan](../plans/0.0.21.md) took these up: the four bugs, csv's
filter and rs-rich-doom in workstream 1, the gaps three clones share in
workstream 2; the rest waits for a round 8, if it runs.

**When all of it has landed and the full gate passes: open two PRs** (the
user asked for this): rs-rich-cli `claude/next-priority-items-3c5p8e` →
`main` (PR template, release handoff comment, drive CI and review), and
rs-rich-doom `claude/doom-frontend` → `main`. Done: rs-rich-cli #757 and
rs-rich-doom #1 are merged, and 0.0.20 is published (see the top of this
note).
