# Noctiluca

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/noctiluca/logo.svg" alt="Noctiluca's logo: a bloom of small terminal windows, linked, glowing in dark water" width="128" align="right">

A terminal web browser on [intuiTUIve](https://crates.io/crates/rs-rich-intuituive).
Chrome loads and runs the page; Noctiluca reads what Chrome laid out and
draws it in cells. Text stays terminal text you can select and copy,
controls are intuiTUIve widgets, and images are media regions.
[Watch the promo](https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/noctiluca/promo.mp4)
(36 s, AI-generated for rs-rich, MIT).

```sh
noctiluca https://docs.rs/serde        # an address
noctiluca ./page.html                  # a local file
noctiluca gh rs-rich                   # a keyword and its words
noctiluca --dump text page.html        # the page's text, for scripts
```

It needs a Chrome or Chromium you install (a system Chrome is preferred,
for its codecs). The browser runs with its sandbox on, so Noctiluca runs
as a normal user, never as root.

- **Reading**: the projection (Chrome's geometry snapped to cells) by
  default; `r` switches to reader mode, one readable column.
- **Going places**: `o` opens an address, a keyword or a search; `f`
  shows link hints; `H` and `L` go back and forward; `/` finds in the
  page; `F1` lists every action with its keys and, when one cannot run,
  why.
- **Forms**: fields, check boxes, radios, selects and sliders are
  intuiTUIve widgets. A field's edit is a draft until Enter; if the page
  changed the value meanwhile, it is a conflict, never overwritten.
- **Video**: a playing video plays in its region, from Chrome's own
  frames, within what your terminal can take (up to thirty frames a
  second, evenly spaced; Kitty, iTerm2, Sixel, then character art when it is short, and
  character art first over SSH). `p` plays or pauses, `[` and `]` seek
  five seconds, `alt+m` mutes, `F4` freezes moving pictures. A paused
  video shows its poster with a play mark. `about:noctiluca` lists the
  codecs your Chrome plays.
- **Sound**: off by default. `--audio` (or `[media] audio = true`) lets
  pages play sound, with Play/Pause, Mute/Unmute and volume controls for
  each video and audio. Sound plays on the machine Chrome runs on, never
  over SSH: run over SSH, it plays on the server.
- **The pixel view**: the page as Chrome paints it, with link hints,
  find, scrolling and text selection over it. The first view in a
  terminal with Kitty graphics, where a scroll sends only the rows that
  came into view; `Alt+X` (or `--pixels`) elsewhere, in Sixel, iTerm2's
  images, or block characters with the page's text as terminal text.
- **Scripts and coding agents**: `--control` (or `--read-only`) listens on
  a socket of your own user; `noctiluca ls` lists the sessions and
  `noctiluca action snapshot`, `click 12`, `type --into 3 TEXT`, … drive
  one. `Ctrl+G` sends an element you pick to an agent. Unix only for now.
- **Safety**: everything a page says is cleaned before it reaches the
  terminal; no escape sequence passes. Downloads are refused. The
  profile is temporary, removed on the way out, unless you keep one
  (`--profile NAME`).
- **Config**: `noctiluca/config.toml` in your config directory, with
  keywords, the search engine, keys, and per-site settings and keys. See
  [`config.sample.toml`](config.sample.toml).

## Image fallback and recovery

Images decode asynchronously through the shared Picture decoder. If original
bytes are unavailable, unsupported or fail decoding, Noctiluca captures the
current model's guarded Chrome pixels as a PNG fallback. A temporary network
cache miss is retried after 500 ms, 2 s, 8 s, then 30 s per attempt (capped).
The last successfully decoded picture stays visible while the same source,
size and revision is replaced. An already decoded SVG drawing also stays visible
during a content revision of that same drawing; its old ownership is retained
separately, and late old-revision results cannot replace it. Changed documents,
nodes, sources, sizes or media kinds start fresh.

Retries respect image readiness and pending document changes. Admission is
limited to eight sources per batch and eight outstanding still decodes, with
one pending attempt per live key. Screenshot failures also back off; unsupported
originals, data URLs and drawings without originals do not poll for original
bytes. A successful original is retained without repeated reads. Retrying a
cache miss does not force lazy loading or make a new browser network request.
A fallback is a still: animation returns only if the original becomes available.

## Cargo features

| feature | default | what it adds |
|---|---|---|
| `avif` | off | AVIF pictures decoded from the bytes the page loaded (rs-rich-art's `avif`, which links libdav1d: `apt install libdav1d-dev`, `brew install dav1d`); off, an AVIF picture is drawn from Chrome's own pixels of its box |
| `__fake-engine` | off | **test-only, outside SemVer**: the binary replays saved page snapshots from the directory `NOCTILUCA_FAKE_ENGINE` names instead of starting Chrome (the PTY test and the docs tapes). Never enable it in a build for users |

## What is promised

Noctiluca is a binary first. For 1.x it promises its command line (flags,
`noctiluca keys`, `noctiluca ls`, `noctiluca action`, exit codes),
`config.toml` and `bookmarks.toml`, the control socket's protocol
([`docs/formats/noctiluca-control.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/formats/noctiluca-control.md)),
`--dump json`'s keys
([`docs/formats/noctiluca-dump.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/formats/noctiluca-dump.md)),
action ids and adaptation rule names. What pages look like is not
promised. The library is small: start Chrome, read a page, embed the
browser in an intuiTUIve app (see [the docs](https://docs.rs/noctiluca)).

## Limitations

- Noctiluca drives Chrome over DevTools and enables its `Runtime` domain
  (it needs it to hear the page's change pings). Some sites' bot checks
  can notice that, and may treat Noctiluca as automation. Noctiluca does
  not try to hide it.
- Sound plays on the machine Chrome runs on, never over SSH.
- Still images show as pictures in reader mode only; the projection shows
  their alt text. Video frames are not drawn yet.

## Documentation

The guide is on the docs site:

- [Noctiluca](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/): the overview, with a recording against a real Chrome
- [Getting started](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/getting-started/): install, the Chrome it needs, a first run
- [Reading and moving around](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/reading/): views, scrolling, link hints, find, bookmarks
- [Forms and controls](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/forms/)
- [Going places and keys](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/keys/): keywords, switches, presets, site keys, every action
- [Sound and media](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/media/)
- [Configuration](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/config/): every key of `config.toml`
- [Privacy and security](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/privacy/)
- [Using it as a library](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/library/)
- [Troubleshooting and FAQ](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/troubleshooting/)
- [What works today and what's next](https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/status/)

The library's reference is on [docs.rs](https://docs.rs/noctiluca). The
design, its phases and what is still to come are in
[`docs/design/browser.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/browser.md).

Long action labels wrap by default in the adaptive projection and source popups.
Set `[adapt] wrap-action-labels = false` or use
`--adapt=-wrap-action-labels` for compact controls. `--no-adapt` also selects
compact labels. Shift+F1 opens a local, scrollable list of full names, including
disabled choices; Escape closes that list without dismissing the website popup.
The binding is configurable as `[keys] page.labels = "..."`; F1 keeps Actions.

Popups use shared intuiTUIve buttons with `Node::wrap_label(bool)`, measured
scrolling and owner-controlled modal scopes. Other applications can use the same
public components; shared buttons remain compact by default. Noctiluca's public
`Rule` enum appends `WrapActionLabels` after `FigureFlow`; exhaustive matches
should account for the added variant.
