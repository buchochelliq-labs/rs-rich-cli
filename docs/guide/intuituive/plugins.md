# Files, sound, images and charts

The plugins: off-by-default features for what only one kind of app uses.
Files that change, a sound card and sound files, images (in half blocks
or real pixels), an app's own `tracing` events, a file manager's
components, and meters, sparklines, spectra and big text. Each is built on generic core pieces from the other
pages.

## Files, sound and images

Off-by-default features bring the outside world in, each working on its
own thread and delivering on the app's thread, between frames. They are
plugins: the core stays generic, and what only one domain uses (files,
sound, images) lives behind a feature, built on generic core pieces.

```toml
rs-rich-intuituive = { version = "0.0.5", features = ["watch", "audio", "art", "files"] }
# PulseAudio and PipeWire sources, and WAV files:
# features = ["pulse", "wav"]
# Raw PCM only, with no dependency:
# features = ["pcm"]
# Meters, sparklines and spectra as nodes:
# features = ["viz"]
# The app's own tracing events in a Log:
# features = ["tracing"]
```

### Files that change (`watch`)

`watch_path(path, |event, cx| …)` wakes the app when a file, or a
directory's entries, change, through notify (inotify, FSEvents,
ReadDirectoryChangesW, kqueue), with no polling. Changes less than 100 ms
apart are one `PathEvent`: each path once, with what last happened to it
(`Created`, `Modified`, `Removed`, `Renamed`). `watch_path_with(path,
WatchOptions::new().recursive().debounce(d), …)` watches a whole tree. The
watcher runs as long as the app, or until its `PathWatch` is `stop()`ped.

```rust
let entries = signal(list_dir(&dir));
watch_path(&dir, move |_event, _cx| entries.set(list_dir(&dir)))?;
```

### Sound (`audio`, `pulse`, `pcm`, `wav`)

`audio::input(device, rate, channels, buffer)` returns a
`Signal<Option<Frame>>`, the shape of `latest`'s: `None` until the first
buffer, then the newest `Frame`, numbered, with `samples` one row a
channel of `buffer` samples from -1 to 1 (through cpal: ALSA, CoreAudio,
WASAPI). Watch the number to see every buffer, silence included. The
newest buffer wins: one that arrives while the app is busy replaces the
one still waiting, so a slow frame drops buffers rather than falling
behind. A device with fewer channels than asked for is spread over the
rows. On Linux the feature needs ALSA's headers to build
(`libasound2-dev`).

- `audio::open(AudioOptions::new().device(id).rate(r).latency(frames)
  .stall_after(d))` opens one before the app, so a missing device fails
  before the terminal is taken; inside the app, `capture.samples()` is
  the signal and `capture.status()` the core's `FeedState` (`Running`,
  `Stalled(since)` on the app's clock, `Failed(why)`, `Ended` once
  `capture.stop()`ped) to end the app on, scope-tui's `--timeout`
  (`.stall_after(None)`: never, as scope-tui's `pulse` source);
  `capture.feed()` is both as the core's `Feed`.
- `audio::devices()` lists the inputs as `Device { id, name, default,
  host }` (none, not a panic, on a machine without sound): the id is
  what `input` takes (ALSA's `null`, `pulse`, `hw:CARD=…`), the name
  what to show. `device.configs()` lists what each can capture
  (channels, rates, buffer sizes, sample format), and `audio::picker(|
  device, cx| …)` is a list to choose one in the app.
- ALSA's `ALSA lib …` complaints are kept off the screen while devices
  are listed and opened; `audio::messages()` has them, and
  `capture.log(log)` sends them to a `Log`.
- **`pulse`** (on top of `audio`) adds `Host::Pulse`: PulseAudio's and
  PipeWire's sources, a sink's monitor among them, through cpal's own
  client (no system library), with `.latency(frames)` as the server's
  buffer.
- With the light **`pcm`** feature (no dependency; `audio` and `wav`
  turn it on), `audio::pcm(reader, Format::S16Le, channels, buffer)`
  reads raw PCM (`parec`'s, `arecord`'s) as buffers, `audio::play(pcm,
  rate)` plays them onto a signal at the sample rate and then silence
  (`latest_iter` at a buffer's time apart), and `Frame`, `Matrix` and
  `deinterleave` are there. A read error ends the buffers and stays in
  `pcm.error()` (`try_next()` gives it as a `Result`).
  `audio::Capture::simulated(frames, period)` is a capture with no sound
  card, its buffers a period apart: a test calls `stall()` (and
  `resume()`) or `fail(why)` on a clone, and sees the status turn
  `Stalled` after `.stall_after(d)` or `Failed`, on the app's clock
  under `wait_for_tasks(true)`. Every source is a `Capture`, the shape
  of a sound card's: `Capture::generated(frames, period)` (a tone, a
  demo signal: `Ended` once the frames run out) and
  `Capture::from_pcm(pcm, rate)` (a file or a pipe played at its rate,
  `Ended` and then silence, as scope-tui pads a file, or `Failed` with
  the read error, scope-tui's "data source returned null"). With
  **`wav`**, `audio::wav(path, buffer)` reads WAV files the same way
  (`seek(to)` reads on from a time), `audio::wav_writer` writes one,
  and `audio::record(samples, path, rate, channels)` records a frame
  signal while the app runs (hound).
- **Playing sound:** `audio::output(OutputOptions::new())` opens a
  sound card output (`audio`; `output_devices(host)` lists them): an
  `Output` to `write` interleaved samples or `write_matrix` buffers to,
  a quarter second queued ahead, with `set_paused`, `set_volume` and
  `clear` (a seek) at once. **`audio::player(PlayerOptions::new()
  .output(out))`** is a music player's model on the core's `transport`:
  `queue(tracks)`, `play_track(i)`, `toggle`, `next`, `previous` (the
  track's start, or the one before in its first three seconds), `seek`,
  `seek_by`, `set_volume`, `set_speed` (the pitch moves with it), with
  gapless playback by default; `player.transport()` is the play head
  for a progress bar, `track()` the one playing, `error()` why one was
  skipped. Tracks are `Source`s (`rate`, `channels`, `duration`,
  `seek`, `next_buffer`): `open_source(path)` opens WAV with `wav`,
  `audio::clip(rate, samples)` is one in memory, and
  `PlayerOptions::opener(..)` takes a decoder of your own. Without an
  output (a test, a machine with no sound card) the transport runs
  alone. Other codecs (MP3, FLAC, Ogg) are later work.

```rust
use intuituive::audio::{self, player, OutputOptions, PlayerOptions};
use intuituive::widgets::{seg_gauge, status_bar};

App::new(move || {
    let mut options = PlayerOptions::new();
    if let Ok(out) = audio::output(OutputOptions::new()) {
        options = options.output(out);    // none: the play head runs alone
    }
    let music = player(options);
    music.queue(tracks.clone());          // WAV files, with the `wav` feature
    music.play_track(0);
    let head = music.transport();
    column([
        text(move || format!("{:?}  {:.0} s", music.track(), head.position().as_secs_f64())),
        status_bar([seg_gauge(move || head.progress(), String::new).width(40)], []),
    ])
    .on_key("space", move |_| music.toggle())
    .on_key("n", move |_| music.next())
    .on_key("plus", move |_| music.set_volume(music.volume() + 0.1))
})
```

For a spectrum, rs-rich-ext's `rich_ext::dsp` has `fft` (any length),
`hann`, `spectrum(samples, rate)` and `spectrum_full`; `bands(spectrum,
n, lo_hz, hi_hz)` (log-spaced, cava's) with `Falloff::gravity(g)` for
bars that fall; `peak_hz(spectrum)` and `nearest_note(hz)` (`("A", 4,
cents)`), and `Tuner` (`tuner.listen(samples, rate)` or
`update(spectrum)`: a `Reading` of the note, octave, cents and Hz,
smoothed within a note, taken at once on a new one, held through a
few quiet spectra) for a tuner; `note_hz` and `NoteTable::ScopeTui` (scope-tui's
rounded table, octave 0 by default); and a test signal without a sound
card: `tone`, `partials`, `noise` and `mix`.

```rust
let samples = audio::input(None, 48_000, 2, 1024)?;
renderable(move || samples.with(|f| oscilloscope(f.as_ref())))
```

The `scope` example rebuilds scope-tui on these pieces: raw PCM from a
pipe or a file (`pcm`), an oscilloscope, a vectorscope and a spectroscope
on rs-rich-ext's charts, and its help in modes (`cargo run -p
rs-rich-intuituive --example scope --features pcm`):

| Oscilloscope | Spectroscope |
|---|---|
| ![scope-tui's oscilloscope, rebuilt](../../media/tapes/scope/oscilloscope.png) | ![scope-tui's spectroscope, rebuilt](../../media/tapes/scope/spectroscope.png) |

### Images (`art`)

`image(path)` is a node that draws an image file in half blocks, sized to
its rectangle and kept to its aspect ratio, decoded on a worker thread
(`loading…` until then). `image_with(path,
ImageView::new().fit(ImageFit::Cover))` fills the rectangle instead
(`Contain` centres, `Stretch` ignores the aspect), `.mode(ImageMode::
Quadrants)` (or `Braille`, `Ascii`) draws with other cells, and
`image_of(move || selected.get(), view)` follows a path that changes, as a
preview pane does. `image_bytes(bytes, view)` and `image_bytes_of(||
cover.get(), view)` draw an image in memory (a cover embedded in a song).

- **Which protocol:** `ImagePresentation::probe(timeout)` asks the
  terminal before the app takes it over (a Kitty graphics query,
  `XTVERSION`, the cell size and the device attributes; rs-rich-ext's
  `graphics::query_graphics`) and returns the policy with the reason, for
  people; `detect()` reads the environment's hints only, and
  `presentation.asserted(Pixels::Kitty)` takes a user's word for it.

- **Real pixels:** `ImageView::new().pixels(Pixels::detect())` (or
  `Pixels::Kitty`, `Sixel`, `Iterm`) with
  `App::graphics(image_graphics())`: the node keeps its half blocks in
  the cells, tagged, and after each frame the app draws the picture
  over them (Sixel, iTerm2) only when it is new, moved or written
  under; for Kitty the cells are its Unicode placeholders and the
  picture is uploaded once, and freed when the app ends. Without the
  app's source a Sixel or iTerm2 view is plain half blocks, so the
  frame stays exact in any terminal.

- **Independent fitted views:** construct an `ImagePresentation` from the
  terminal feature facts and supported `PixelFormats`, then use
  `presentation.picture(&picture)` and `presentation.graphics()` for pictures
  that can appear in multiple fitted sizes or versions at once. This opts into
  distinct Kitty resources while retaining the logical picture ID. Keep the bound
  picture alive while using prebuilt lines. The legacy `Picture` lines and
  encode/prepare APIs retain their original ID pairing; callers using them
  directly should avoid simultaneous different fitted views of the same ID.
  Logical IDs prefer the representable 24-bit Kitty range and wrap to free IDs;
  bindings are bounded, and unavailable Kitty resources fall back to cells.

  Bound native lines carry compact checked provenance, including exact source
  columns, so cropping, moving and adjacent copies retain their picture identity
  and background policy through `Screen` writes and blits. Read it with
  `PictureTag::of`, `column_of`, `background_of` and `binding_of`; its metadata
  representation is private. Values outside the compact range use legacy
  metadata. Public `PictureTag::style()` / `style_at()` and unbound picture lines
  keep their existing representation, and unrelated styles and metadata survive.

  A manual `Driver` loop must call `driver.output_written()` after each returned
  frame output has been successfully consumed in order. Use
  `driver.finish_output()` for final cleanup: its `write_to(&mut writer)` retains
  reservations across a failed or partial write and resumes on retry. For a
  sink with its own write operation, write `as_str()` in order and call the
  token's `output_written()` only after success. The legacy `finish()` returns
  a string; it cannot retain reservations while those bytes are pending.

- **A whole frame as tiles:** `tiles_of(|| tiles, Pixels::Kitty)` draws
  the tiles of rs-rich-art's `tiles::Tiler`, which fits each frame (a
  browser's screencast, an emulator's screen) to its cells and cuts it
  into tiles of 8 by 4 cells; a tile whose pixels did not change keeps its
  picture's id and version, so with `image_graphics` only the tiles that
  changed go up again. A caret blinking is one tile; a page scrolling
  changes nearly all of them. For a document that scrolls by whole rows,
  `tiles::ScrollTiler` keeps tiles one row high by the document row they
  show, so a scroll sends only the rows that came into view; and
  `cells::color_cells` turns a frame into half-block, quadrant or sextant
  cells where there is no graphics protocol. Noctiluca's pixel view is
  built on all three.

Any other picture drawn in pixels goes the same way: `App::graphics(source)`
takes an rs-rich-ext `PlacementSource` (`image_graphics()` is the image
nodes') and draws its Kitty, iTerm2 or Sixel images over the cells after
each frame, as rs-rich-ext's `Surface` does: placements that are new,
moved, on another animation frame or written over are drawn again, and an
overlay that went away has its cells repainted. The cells under a
placement are what a terminal without graphics shows.

Graphics sources receive the composed `Screen` through
`PlacementSource::placements_from_screen(&screen, cell_pixels)`. The stock
`image_graphics()` source borrows surviving cells and their styles to find
placements, including clipping and overlays. Manual painters can call this
method too. Existing sources need no changes: its provided implementation
exports the screen to a `Frame` and calls `placements_with_metrics`, which
continues to default to the required `placements` method. Frame-based callers
remain supported. As before, manual painters must call `output_written()` only
after successfully writing the ordered drawing and cleanup output.

A file manager's other parts are in the `files` feature: `files::filetype`
(Yazi's icons and type colours, MIME types, a Nerd Font check) and
`files::fs` (local times, owner and group names); see
[A file manager's plumbing](#a-file-managers-plumbing). rs-rich-ext's
`palette::style_from_color_name("DarkGray")` (re-exported by
rs-rich-ratatui) reads a ratatui colour name, as a ported app's options
take them, as a rich style.

## Logs from `tracing` (`tracing`)

The **`tracing`** plugin, off by default, shows an app's own `tracing`
events in a [`Log`](lists.md#logs), as they happen, from any thread:
ratatui's `tracing` example writes them to a file and leaves an in-app
pane to the third-party tui-logger.

```toml
rs-rich-intuituive = { version = "0.0.6", features = ["tracing"] }
```

```rust
use intuituive::log::{tracing_layer, Severity};
use tracing_subscriber::prelude::*;

let mut made = None;
let app = App::new(|| {
    let log = Log::new(5_000);
    log.set_level(Some(Severity::Debug));
    made = Some(log);
    row([
        log.targets_view().panel("Targets").fixed(26),
        log.view().focusable().panel("Log").flex(1),
    ])
});
let subscriber = tracing_subscriber::registry().with(tracing_layer(made.unwrap(), app.proxy()));
tracing::subscriber::set_global_default(subscriber)?;
tracing::info!(port = 8080, "listening");
app.run()
```

- **`tracing_layer(log, proxy)`** is a `tracing_subscriber` layer: add it
  to your subscriber next to any other (a file, an `EnvFilter`).
  `install_tracing(log, proxy)` makes a subscriber of it alone the global
  default.
- **`TracingFeed::new(log, proxy)`** sets it up first: `.capacity(n)` (the
  events that may wait for the app, 1,024 by default), `.fields(false)`
  (leave out `key=value` after the message) and `.spans(false)` (leave out
  the `outer:inner:` spans before it); then `.layer()` or `.install()`.
- Each event becomes a line with its level and target, so the log's
  [level, target and text filters](lists.md#levels-targets-and-filters)
  and its targets panel work on it. The message shows as written: square
  brackets are not markup.
- It is built on rs-rich-ext's `EventLayer` and a bounded
  [`ChannelSink`](../ext/logging.md#into-a-log-view-channelsink): the
  thread that logs never waits for the app. When the app falls behind,
  what the channel cannot take is dropped and counted, and the log gets
  one `… 12 events dropped` line. The app's thread takes what waits a
  batch at a time, between frames.

The `tracing` example rebuilds ratatui's: a worker thread logging at
random levels, the log pane with its targets panel, a filter box and a
status line (`cargo run -p rs-rich-intuituive --example tracing --features
tracing`). Scrolled back, three lines up:

```text
--8<-- "crates/rich-intuituive/tests/snapshots/tracing_scrolled_back.txt"
```

## A file manager's components

The off-by-default `files` feature (`archive` adds archive previews and
extraction) has the parts of a file manager such as Yazi as components, in
`intuituive::files`: the core's generic pieces (see [Browsing, jobs,
finding and previewing](browsing.md#browsing-jobs-finding-and-previewing)) with a
file system plugged in, on the feature's own `listing`, `open`,
`file_ops`, `trash` and `git` (see [A file manager's
plumbing](#a-file-managers-plumbing)):

```toml
rs-rich-intuituive = { version = "0.0.5", features = ["files", "watch", "art"] }
```

```rust
use intuituive::files::{miller, selection, tabs, MillerOptions, Yank};

App::new(|| {
    let columns = miller(start.clone()).icons(true).ratios(1, 4, 3);
    let picked = selection(columns);
    let strip = tabs(columns);
    let yanked = signal(None::<Yank>);
    let view = columns.view_with(
        MillerOptions::new()
            .markers(Yank::markers(yanked))
            .hovered_caps("\u{e0b6}", "\u{e0b4}"),
    );
    columns
        .navigation(column([strip.strip().fit().fixed(1), view.flex(1), status(columns)]))
        .on_key("space", move |_| picked.toggle(columns.hovered_path().unwrap()))
        .on_key("y", move |_| yanked.set(Some(Yank::copy(columns.targets()))))
})
```

- **Miller columns:** `miller(start)` is the core's `miller_of` over the
  directory tree: the parent directory, the current one and a preview of
  the hovered entry, in panes whose rails the
  mouse drags, as signals (`cwd`, `cursor`, `hovered`, `hidden`, `sort`,
  `linemode`, `find`) in a `Copy` struct. Each directory remembers the
  entry last hovered in it; a click in the parent column goes there, one
  in a directory's preview enters it. `columns.navigation(node)` binds
  Yazi's movement keys (`j`/`k`, `h`/`l`, `g g`/`G`, Ctrl+D/U, `J`/`K` for
  the preview); `cd`, `enter`, `leave`, `arrow` and `refresh` are there
  for your own. With `watch` both directories follow the disk. The cursor
  stays on its entry, by path, through a re-sort, a filter, hidden files
  shown and a refresh. `find_next(previous)` is Yazi's `n` and `N` over
  the find query (the core's `list_search`), and `visited()` the
  directories shown so far. `columns.navigation_with(node, &[(Move::Up,
  "k up", "Previous file"), ..])` and `columns.go(Move::Top)` bind the
  moves in Yazi's own words (the core's, forwarded; `files::Move`).
- **Column options:** `view_with(MillerOptions::new() …)` takes markers,
  git signs (`.git(status)`), the hovered row's rounded ends in its type
  colour (`.hovered_caps(open, close)`, on the list's
  `highlight_layer(Under)`), a context handler
  (`.on_context(|entry, cx| ..)`: a right press, the menu key or
  Shift+F10 on an entry), how a binary file previews (`.binary(..)`),
  previewers, and any list option through the core's hooks
  (`.current(|list| list.wheel_step(1))`, `.parent(..)`, `.preview(..)`).
- **Tabs:** `tabs(columns)` keeps a directory and a back/forward history
  per tab (the core's `tab_set` and `history`): `open`, `close_active`,
  `switch`, `cycle`, `swap`, `back` and `forward` (Yazi's `H` and `L`),
  `rename`, and `strip()`, a tab strip of their titles. Wherever the
  columns go, the active tab follows. With a `selection` over the same
  columns, each tab has its own selection and visual mode behind the one
  handle (`MultiSelect::scoped`): `v` in one tab leaves the others as
  they were.
- **The selection and yanking:** `selection(columns)` is the core's
  `multi_select` over the current column by path, marked in the columns,
  with a visual range that follows the cursor (`visual(unset)`,
  `end_visual`); `columns.targets()` is what an action acts on, the
  selection or else the hovered file. `Yank::copy(paths)` and
  `Yank::cut(paths)` hold what `y` and `x` took: `Yank::markers(signal)`
  marks them, `yank.paste(into, Conflict::Rename)` is the `Op` to run,
  and `yank.link(into, kind)` the one that links them instead (Yazi's
  `-`, `LinkKind::Symbolic { relative: false }`; `_`, relative; Ctrl+-,
  `LinkKind::Hard`), as rs-rich-ext's `Op::Link`. The parent column marks
  the selection too, by path, in the theme's `marker.selected`
  (`marks_by`).
- **A directory model:** `dir_model(|| Some(dir))` holds a directory's
  entries as memos, sorted (`model.sort`), hidden files shown or not
  (`model.hidden`), filtered (`model.filter`, smart case), read again on
  `refresh()`. `.watch()` follows the disk (`watch` feature); `.sniff()`
  types each file by its first bytes on a worker thread, so a PNG named
  `.txt` still gets the image colour. `git_status(model)` loads `git
  status` beside it; it is opt-in, as git reads the repository's own
  configuration (a clean filter in its `.gitattributes` can run), so an
  app that browses directories it did not make leaves it off or makes it
  a setting. A directory lists at most 100,000 entries
  (`model.limit` sets another); `model.more()` counts the rest.
- **A file list:** `file_list(model, cursor, FileListOptions::new()
  .icons(true).linemode(mode).find(query).git(status).markers(..))` is a
  lazy list of rows as Yazi draws them: the type's colour across the row
  (so the hovered bar takes it), a marker column, find matches picked
  out with the hovered one's place (`[2/5]`), a git sign and the line mode
  (`Linemode::Size`, `Permissions`, `Mtime`, `Btime`, `Owner`) at the
  right. `entry_markup` and `linemode_cell` are the pieces on their own.
- **A preview pane:** `preview(move || hovered_path(), PreviewOptions::new())`
  is the core's `preview_of` keyed by the path: it loads off the app's
  thread whenever the path or the pane's width
  changes and picks a renderer by type: a directory's entries, text
  highlighted, an image (`art`; described without it), an archive's
  entries (`archive`), a hex dump of anything else. A result for a path
  no longer shown is dropped, and a slow one clears the pane after 150 ms
  (on the app's clock); the first frame already shows the hovered
  entry's. `.previewer(|path, mime, settings| ..)` adds your own;
  `.binary(BinaryPreview::FileType)` shows a binary file as `file -bL`
  classifies it (`Previewer::file_type()`, a MIME description without
  `file`) instead of a hex dump. `Previewer::command("application/pdf",
  &["pdftoppm", "-png", "-singlefile", "-f", "1", "-l", "1", "%s"])` runs
  an external previewer, as Yazi's `pdftoppm` and `ffmpegthumbnailer`
  (`video/*` with `-o %o`; its output, at most 16 MiB, goes in a
  directory of the process's own): output that is an image is shown as one
  (with `art`), anything else as text; `%s` is the path, `%o` a file to
  write to, `%w` the pane's width.
- **Opening:** `open_with(cx, &opener, paths, |cx| ..)` runs one of
  `files::open`'s openers (`opener_rules()` is Yazi's defaults): a
  blocking one (the editor) gets the terminal through `cx.handoff_then`,
  the others run in the background; `Launch::Extract` extracts beside the
  archive. `open_with_tasks(cx, &opener, paths, jobs, |cx| ..)` runs
  extraction as jobs of a task list instead.
- **Background jobs:** `tasks()` is the core's `jobs` with file
  operations as the work: it runs copies, moves, deletes, trashing
  (`jobs.run(Op::Copy { .. }, |report, cx| ..)`) and extraction
  (`jobs.extract(..)`) each on a thread, with progress a few times a
  second and a cancel token; `tasks_panel(jobs)` lists them with progress
  bars (`x` cancels, Yazi's `w`). A job with errors stays listed.
  `tasks().on_fail(|job, cx| ..)` hears every failure in one place, and
  `tasks_panel_with(jobs, JobsPanelOptions::new().failed_title(false))`
  then leaves the title out of a failed row, so nothing is told twice;
  `jobs.summary()` is `(share done, running, failed)` for a
  `seg_gauge` in the status line.
- **A streaming finder:** `finder(walk(root), |path, cx| ..)` is the
  core's `fuzzy_list` over a directory walk that runs on its own thread:
  results show while it goes on (`12/3400 (loading…)`), and the walk
  stops when the finder's screen closes. `finder_with(.., FuzzyOptions
  ::new().title("Find").border(Border::Rounded))` looks as any fuzzy list
  does; Esc closes its modal (or runs `.on_cancel(..)`).
- **Frecency:** `frecency().follow(columns)` counts a visit to each
  directory shown and ranks them as zoxide does (`ranked()`, best
  first), in a small file in the user's state directory (`state_dir()`,
  the core's `state_dir("intuituive")`; `frecency_at(file)` names one):
  the core's `FrecencyStore` keyed by paths, so two windows' visits add
  up. Yazi's `Z` across sessions.
- **Searching:** `search(root, query, SearchKind::Name | Grep)` runs
  `fd` or `rg` (else a walk of its own), its results streaming in;
  `columns.show_search(found)` lists them as a level of their own at the
  root (the core's `overlay`, Yazi's `search://` folder), each named by
  its path from the root and previewed as any entry: `l` on a directory
  found goes there, `h` goes back to the directory searched, on the
  entry hovered before, and `end_search()` does too (Yazi's `s` and
  `S`).
- **A file picker:** `pick_file(cx, start, |path| filter, |path, cx|
  ..)` asks for a file in a modal of Miller's columns: Enter enters a
  directory or picks a file the filter takes (one it refuses stays, with
  a warning), Esc cancels. Bubbles' `filepicker`, Textual's
  `DirectoryTree` in a dialog. `pick_files(cx, start, |path| filter,
  |paths, cx| ..)` picks several (#455): Space or Tab marks the hovered
  file in any directory (a `files::selection`, kept by path), and Enter
  gives every marked file in the order marked (`MultiSelect::in_order`),
  or the hovered one when none is.
- **The spotter, bulk rename, a shell:** `spot(path)` is the core's
  `facts` with a file's name, path, MIME type, size, mode, owner, times
  and link target. `bulk_rename(cx, paths, |renamed, cx| ..)` edits the
  names in `$EDITOR` (the core's `cx.edit_text`) and renames what changed when it ends
  (files may swap names; a name in use is reported). `shell(cx, paths,
  ShellOptions::new())` prompts for a command and runs it on them as
  Yazi's `;` (in the background, or as a job with `.tasks(jobs)`) or `:`
  (`.block(true)`: the terminal handed over), `"$@"` the paths and `$0`
  the hovered file (`.hovered(..)`).
- **A path header:** `path_crumb(|| cwd)` is the core's `breadcrumb` over
  a path's parts (`path_parts`), `/` between them and the home directory
  as `~` (`path_crumb_at(.., Some(home))` names it).
- **A hex view:** `hex_view` is the core's (`widgets::hex_view`),
  re-exported.
- **The trash everywhere:** `Op::Trash` uses `files::trash::send`:
  the FreeDesktop trash on Linux and the BSDs, the Finder's on macOS, the
  Recycle Bin on Windows (on a drive that has one: elsewhere it refuses,
  rather than letting the shell delete for good).

Image previews draw in pixels with the `art` feature's `Pixels` and
`image_graphics` (see [Images](#images-art)).

The `files` example is a Yazi clone on these components (`cargo run -p
rs-rich-intuituive --example files --features files,watch,art`):

![Yazi's three columns, rebuilt: parents, the current directory and a preview](../../media/tapes/files/files.png)

| Tabs | A selection |
|---|---|
| ![Two tabs in the strip](../../media/tapes/files/files-tabs.png) | ![Files selected, marked in the column](../../media/tapes/files/files-select.png) |

## A file manager's plumbing

The components above are built on modules that need no terminal, in
`intuituive::files` with the same feature (moved from rs-rich-ext in
0.1.0): a `ls`-like command can print the same rows. Only the editor and
the system's opener are the core's, as any app edits text and opens links:
`intuituive::open::{editor, system_opener}`.

### File-type icons and MIME types

`files::filetype` gives the glyph and colour
[Yazi](https://github.com/sxyazi/yazi) shows by default for a file: its
`theme-dark.toml` and `theme-light.toml` presets, whose glyphs and colours
come from nvim-web-devicons.

```rust
use std::path::Path;
use intuituive::files::filetype::{icon_for, icon_with, Appearance, FileFlags};

let (glyph, colour) = icon_for(Path::new("main.rs"), false);
let line = format!("[{colour}]{glyph}[/] main.rs"); // console markup

// Links, devices, executables, the hovered folder, the light preset:
let flags = FileFlags::of(path)?;
let icon = icon_with(path, flags, Appearance::Light);
```

The lookup is Yazi's: a directory by its name; a file by its name, then its
last extension (`gz` for `a.tar.gz`), each exactly and then in lower case;
then the conditions (an orphan link, a link, a device, a directory, an
executable, any file).

- **Type colours:** `style_for(mime, flags)` is Yazi's `[filetype]` rules as
  a rich style: images `yellow`, audio and video `magenta`, archives `red`,
  documents `cyan`, an orphan link `on red`, an executable `green`, a
  directory `blue`.
- **MIME types:** `mime_for_path(path)` goes by the extension (about a
  hundred common ones), `mime_from_bytes(head)` by magic numbers (images,
  audio and video containers, archives, PDF, fonts, SQLite, WebAssembly,
  ELF, Mach-O and PE), and `mime_for(path)` reads at most 512 bytes and
  tries both, answering `inode/directory`, `inode/x-empty`, `text/plain` or
  `application/octet-stream` when nothing else fits.
- **In the background:** `mime_batch(&paths)` sniffs many files at once
  (at most 512 bytes each), for a listing that colours its rows by type
  once a worker thread has read them, as Yazi's fetchers do.
- **Nerd Fonts:** the glyphs need one. No terminal reports its font, and the
  glyphs are in the Private Use Area, so a cursor-position probe measures
  them as one cell either way: nothing can *detect* the font. `nerd_font()`
  says what can be known: `RICH_NERD_FONT` (or `NERD_FONT`) set to `1` or
  `0`, else whether a Nerd Font file is installed in the usual font
  directories (which the terminal may not use, and which a session over SSH
  cannot see). `nerd_font().likely()` is the yes or no.

### Local times and owners

`files::fs` fills a listing's other columns.

```rust
use intuituive::files::fs::{group_name, short_local_time, user_name};

let meta = std::fs::metadata(path)?;
let when = short_local_time(meta.modified()?); // `10/18 14:05`, or `10/18  2024`
#[cfg(unix)]
let owner = {
    use std::os::unix::fs::MetadataExt;
    format!("{}:{}", user_name(meta.uid()).unwrap_or_default(), group_name(meta.gid()).unwrap_or_default())
};
```

- `local_time(time, "%Y-%m-%d %H:%M")` formats with `strftime` codes in the
  local time zone; `short_local_time` is `ls -l`'s and Yazi's short form.
  Both go through chrono (with its `clock`, reading the zone through
  iana-time-zone), which `files` brings in.
- `user_name(uid)` and `group_name(gid)` look the system's user database up
  (`getpwuid_r`, `getgrgid_r`; no extra dependency) and remember each
  answer. Off Unix they return `None`.

### Directory listings and walks

`files::listing` reads a directory as a
file manager shows it:

```rust
use intuituive::files::listing::{read_dir, readable_size, Sort, SortBy};

for entry in read_dir(dir, false, Sort::by(SortBy::Natural))? {
    println!("{:>6} {}", readable_size(entry.size), entry.name);
}
```

- **`Entry`** has the name, whether it is a directory (a link to one
  counts), its size, mode, owner, times, and where a link points (and
  whether its target is missing). `Entry::read(dir, name)` reads one.
- **`Sort`** is Yazi's `sort_by`: alphabetical (the default), natural
  (`a2` before `a10`), modified, created, extension, size or random,
  reversed or not, directories first unless `dirs_first` is off. Hidden
  files (a leading dot) are left out unless asked for.
- **Line-mode cells:** `readable_size` (`1.4K`), `permissions`
  (`drwxr-xr-x`), `owner` (`user:group`); `find_ranges(name, query)` is
  where a smart-case search matches a name.
- **`walk(root)`** goes through a tree depth first as an iterator, reading
  each directory only when it gets there, so a finder shows its first
  results at once: `.hidden(true)`, `.max_depth(n)`,
  `.skip_dir(".git")`. Links are listed, never followed.

### Opening files

`files::open` is Yazi's `[opener]` and `[open]` tables as data. An
`Opener` says how (`Launch::Editor`, `System`, `Reveal`, `Shell(run)`,
`Extract`) and whether it takes the terminal (`block`); a `Rule` picks
openers by MIME type or name glob (`text/*`, `{audio,video}/*`, `*/` for a
directory); the first rule that matches decides.

```rust
use intuituive::files::open::{Launch, Opener, Rule, Rules};

let rules = Rules::yazi()
    .opener(Opener::new("view", "View", Launch::Shell("less \"$@\"".into())).block(true))
    .prepend(Rule::name("*.log", &["view", "edit"]));
let openers = rules.matching(path, mime); // the first is what Enter uses
let commands = openers[0].commands(&[path.to_path_buf()]);
```

It builds `Command`s and runs nothing: the core's `open::editor()` is
`$EDITOR` (else `vi`), `open::system_opener()` is `$OPENER` (else
`xdg-open`, `open`, or `cmd /C start`), and a shell command runs in `sh -c`
with the files as `"$@"`. `rules.shared(&files)` is what every file of a
selection can be opened with. `files::open_with` runs one from an app.

### File operations

`files::file_ops::run(&op, &cancel, &mut progress)` copies, moves,
deletes or trashes, calling `progress` with bytes and items done (after
every 256 KiB) and stopping at the next of those once the
rs-rich-ext's [`CancelToken`](../ext/workflows.md#cancellation) is cancelled. A file half copied
is removed; what was done before stays.

```rust
use rich_ext::cancel::CancelToken;
use intuituive::files::file_ops::{run, Conflict, Op};

let op = Op::Copy { from: paths, into: dir, conflict: Conflict::Rename };
let report = run(&op, &CancelToken::new(), &mut |p| println!("{:.0}%", p.fraction() * 100.0));
```

- A name that is taken gets `_1`, `_2`… before its extension
  (`Conflict::Rename`, Yazi's default), or is replaced (`Overwrite`) or
  left (`Skip`); `unique(path)` is the rule on its own.
- A directory is never pasted into itself; a cut pasted where it is stays.
- A move is a rename where it can be, else a copy and a delete.
- `Op::title()` names it for a task list (`Copy 3 items to docs`);
  `under(dir, typed)` turns a typed name into a path that cannot climb out
  of `dir`.

### The trash

`files::trash` keeps the
[FreeDesktop.org trash](https://specifications.freedesktop.org/trash-spec/latest/),
the one GNOME Files, Dolphin, Thunar and `trash-cli` share:

```rust
let item = intuituive::files::trash::put(path)?;   // moved, with where and when
for item in intuituive::files::trash::list()? { println!("{}", item.original.display()); }
item.restore()?;                           // back where it was
```

A file on the home directory's file system goes to `~/.local/share/Trash`;
one on another mount to that mount's `.Trash/$uid` or `.Trash-$uid`, so
nothing is copied across devices. On macOS and Windows, whose bins the
Finder and the shell keep, `put` and `list` return an `Unsupported` error
that says so. `Trash::at(dir)` is a trash directory you name, anywhere
(the tests use one). A mount's trash was written by whoever prepared the
drive: an item whose path is absolute or climbs out of the mount is not
listed, and `restore` never replaces a file that took its place.

### Git status

`files::git::status(dir)` runs `git status --porcelain=v1 -z
--ignored=matching` (no git library) and returns a `GitStatus`, or `None`
outside a work tree. `status.of(path)` says what happened to a path:
`Change::Modified`, `Added`, `Deleted`, `Untracked`, `Ignored` or
`Conflicted`; a directory takes the greatest change inside it, and a file
in an untracked or ignored directory takes the directory's. `letter()`,
`glyph()` and `style()` are the sign and colour Yazi's git plugin shows.
`parse_porcelain(root, bytes)` reads output taken some other way. git
runs with `core.fsmonitor` off, so no monitor the repository names is
started; a clean filter its `.gitattributes` picks can still run, as in a
shell.

### Archives

`files::archive` (the `archive` feature: `zip` with deflate only, and
`flate2`'s pure-Rust backend) reads tar, tar.gz and zip files:

```rust
use intuituive::files::archive::{default_dest, entries, extract};

for entry in entries(path)? { println!("{} {}", entry.size, entry.path); }
let done = extract(path, &default_dest(path))?; // `docs.tar.gz` → `docs/`
```

Extraction is careful with what an archive says: an entry that is absolute
or climbs out with `..` is refused, links are not made, nothing is
overwritten and set-id bits are dropped; `done.skipped` lists what was
left out and why. It is bounded: 4 GiB and 1,000,000 entries by default,
checked while it writes (`extract_with_options` and `ExtractOptions` set
others), and a preview lists an archive's first 1,000 entries
(`entries_up_to`). `extract_with` reports progress and can be cancelled,
as `file_ops::run` does. Tar is read by the module itself (ustar, GNU long
names, pax paths).

## Levels, sparklines and big text

Nodes for a dashboard or an audio app, drawn by rs-rich-ext's charts
from closures that read signals. The meters, sparklines and spectra are
the **`viz`** plugin, off by default (they show one domain's data, levels
and spectra, so they are not in the core); `big_text` is `art`'s, and
`digits` is in every build:

```toml
rs-rich-intuituive = { version = "0.0.5", features = ["viz"] }
```

```rust
use intuituive::{big_text, meter_with, sparkline};
use rich_ext::chart::MeterScale;

row([
    meter_with(move || rms.get(), move || peak.get(), |m| {
        m.label("L").readout(true).scale(MeterScale::Decibels { floor: -60.0 })
    })
    .hold(Duration::from_secs(1))
    .flex(1),
    sparkline(move || history.get()).fixed(20),
])
big_text(move || format!("[accent]{:02}[/]:{:02}", minutes.get(), seconds.get()))
```

- **`meter(level, peak)`** is a `LevelMeter`: a bar green to red with a
  mark at the peak; `.hold(duration)` adds a mark that keeps the highest
  peak for that long, as a DAW's meter does. `meter_with(level, peak,
  configure)` sets up its label, readout, decibel scale or orientation.
- **`sparkline(values)`** is a `Sparkline` of what the closure returns,
  one cell a value (resampled when there are more): keep a history the
  node's width long. `sparkline_with` configures it.
- **`spectrogram(spectra)`** is a `Spectrogram`, a waterfall: the closure
  returns the spectra to show, oldest first (the core's `recent(spectrum,
  rows)` keeps them), the newest drawn at the top. `spectrogram_with`
  sets its resolution, log scale, bounds and range.
- **`bar_spectrum(bands)`** is a `BarSpectrum`, cava's bars: a column per
  band from the bottom, in eighths of a cell. Feed it `dsp::bands` of a
  spectrum through a `dsp::Falloff` (or `smoothed` per band);
  `bar_spectrum_with(bands, |b| b.mirror(true).range(1.0))` mirrors it,
  the low bands in the middle, and `described(|| BarSpectrum::stereo(l,
  r))` shows two channels.
- **`big_text(markup)`** (the `art` feature) draws markup in FIGlet
  letters with rs-rich-art's bundled font, each run in its style: a
  clock, a readout, a title.
- **`digits(markup)`** draws markup three rows tall in box-drawing
  glyphs, as Textual's `Digits`, in every build (no font): `0`-`9`,
  `A`-`G`, `+ - = / % ( ) : . , #` and the space, any other character as
  it is. A clock, a counter or a note name where the `art` feature is
  off.
- **`tuner(|| reading)`** (`viz`) is a tuner's readout of an rs-rich-ext
  `dsp::Tuner` reading: the note in `digits`, a needle from flat to sharp
  with the note in the middle, and the frequency and cents, green within
  5 cents, yellow within 15, red beyond; `no signal` without one.

Each says what it shows to a screen reader: the meter its level, peaks and
band, the sparkline its range and trend, the spectrogram its range and
where the newest spectrum peaks, the bar spectrum its loudest band, big
text and digits their text.

### Charts with a cursor

The `viz` plugin's **`line_chart(series)`**, **`bar_chart(bars)`** and
**`heatmap(grid)`** are rs-rich-ext's `LineChart`, `BarChart` and
`Heatmap` as nodes, over closures that read signals, with a row under
each for a readout:

```rust
use intuituive::{HeatGrid, Window, bar_chart, heatmap, line_chart};
use rich_ext::chart::Series;

line_chart(move || vec![Series::from_values("load", load.get()), Series::line("p95", p95.get())])
    .chart_window(Window::Span(Duration::from_secs(60)))
bar_chart(move || queues.get())                 // Vec<(String, f64)>
heatmap(move || HeatGrid::new().columns(days.clone()).row("api", api.get()))
```

- With the focus, ← and → move a cursor along the x axis (a bar chart's
  ↑ and ↓ too; Home and End to the ends; Esc takes it away), and the
  pointer moving over the plot or a column (a click on a bar) puts it
  there. Its column, or bar, is drawn in the theme's `chart.cursor`
  style (`reverse`), and the readout says what is under it: `x 3 ·
  load 5 · cpu 2` (each series' nearest value), `db 7`, `tue · api 4 ·
  web 6`. Without a cursor it reads the newest.
- **`.chart_window(window)`** keeps the newest data of a stream:
  `Window::Last(n)` points of each series, bars or columns, or
  `Window::Span(duration)` of x (read as seconds) before the newest
  point. The chart draws again only when what is in view changes.
- `line_chart_with`, `bar_chart_with` and `heatmap_with` take a closure
  that configures the chart (`|c| c.y_range(0.0, 100.0)`).
- A screen reader hears an image named by the chart's kind and its
  series, bars or rows (`Line chart: load, cpu`), valued by the readout.

For a scope's persistence (older traces fading, as a phosphor's), the
`viz` plugin's **`persistence(|| frames)`** draws rs-rich-ext's
`chart::Persistence` of the last frames (`recent(trace, 8)`) on a
`Chart`, each older one fainter, the newest on top, the axes spanning the
points; `persistence_with(frames, |p| p.style("#33ff66").fade(0.2),
|chart| chart.x_axis(..))` sets up the trace and the chart.

```rust
let traces = recent(trace, 8);
persistence_with(move || traces.get(), |p| p.style("#33ff66").fade(0.2), |chart| chart)
```
