# Pictures, video and sound

Noctiluca 0.0.23 draws a page's pictures where the page puts them, moves
its animated GIFs, and plays its videos in their regions, with their sound
(except over SSH: see [Sound](#sound)).

## Pictures and video

Pages read as terminal text, with their real pictures where the page puts
them. Noctiluca draws them itself, with rs-rich-art and intuiTUIve: Kitty,
Sixel or iTerm2 pixels when the terminal has them (`--images`, or `auto`),
half blocks anywhere else. Chrome only lays the page out and hands over
the files it loaded.

- **Pictures** come from the page's own files (an `<img>`, a `<picture>`,
  a CSS background on a box with no text), at their own quality, when
  they are PNG, JPEG, GIF or WebP; else from Chrome's pixels (an SVG, an
  inline `<svg>` drawing, an AVIF). Each fills the box Chrome gave it. A
  build with the `avif` feature (`cargo install noctiluca --features avif`)
  decodes AVIF from the page's own files too; it links the C library
  libdav1d, which must be installed first (`apt install libdav1d-dev`,
  `brew install dav1d`, vcpkg's `dav1d` on Windows). A
  picture's alt text stands in its box, wrapped, until the picture is
  drawn over it, and where none is drawn (`--images none`, a picture that
  never loads). Where pictures are drawn as cells, a picture under three
  rows with a name (a masthead's logo) keeps its name in its box when the
  name reads there: two rows of cells are a smear, the name is not. With
  the `captions` adaptation on, a picture with alt
  text and no caption of the page's gets an `Image: …` line under it
  instead.
- **Small pictures in a line** (a chat's badges and emotes, an icon) are
  drawn in their line.
- **Animated GIFs and WebPs** move. Kitty plays them itself, for no further bytes;
  elsewhere each frame is sent only when the terminal has room for it,
  at most `[media] fps` a second (30 unless you set it). `F4` freezes every moving picture, and their
  bytes stop.
- **Video** shows its poster with a play mark. `p` plays it in its region,
  from frames Chrome paints, only while it plays: up to 30 frames a
  second, evenly spaced, as many as your terminal can take; `[` and `]`
  seek five seconds; `Alt+M` mutes. Once it plays, the status line says
  `media PLAYING 0:03 / 0:05` (and `PAUSED` when you pause it); a video
  nobody started is not named there, though its keys are in the key row.
  Any `<video>` plays the same way, whatever the site.
- **Within the terminal's bandwidth.** Moving pictures share a byte budget
  (`[media] bandwidth`, else 4 MB a second here and 256 kB over SSH to
  start, then the rate your terminal is measured taking output at: here
  up to 32 MB a second, so a fast terminal gets the full frame rate; over
  SSH only ever lower), at most `[media] fps` frames a second. Short of it, a picture steps down:
  Kitty, then iTerm2, then Sixel, then half blocks. Over SSH, video starts
  as half blocks unless `--images` names a protocol.
- **Only what plays is cast.** While one video plays wholly inside
  Chrome's view, Chrome paints and encodes that region alone, not the
  whole viewport; the page does not see it. In Kitty graphics its frames
  go zlib-compressed. A page that keeps changing as it plays (a player's
  clock and progress bar) is read again at most once a second while the
  video plays, and its frames go on meanwhile.

![A news page in Noctiluca: a picture with its caption, a headline, and a video's poster](../../media/tapes/news/news.png)

![A video page in Noctiluca: the player, the channel's avatar and buttons, and thumbnails side by side](../../media/tapes/media-grid/grid.png)

Both are local test pages (`news.html`, `media-grid.html`), drawn as the
proof of concept drew real sites: page text as terminal text, pictures
inline with their captions, a video's poster with a play mark, the mode
and address in the header, the media's state, the row and the keys in
the status line. See [the recordings](../../recordings.md#a-news-page).

## Sound

Sound is **on** when Noctiluca runs on your own machine: pages play
through Chrome as a desktop browser does (sites still mute autoplay until
you play something). `--mute` (or `--no-audio`) keeps every page quiet.

When Noctiluca itself runs **over SSH** (`SSH_CONNECTION` or `SSH_TTY` is
set), Chrome runs on the far machine and its sound would play there, so it
starts muted and the status line says `sound off over SSH (--audio)`. Turn
it on with `--audio`, or for every run with the config:

```toml
[media]
audio = true
```

`--ssh HOST` is different: Chrome runs here and only its network goes
through the far machine, so sound plays here as usual.

**Sound plays on the machine Chrome runs on.** No terminal can carry
sound. Run Noctiluca over SSH, and the sound plays on the server, never on
your machine.

Sound is a switch of the browser's launch, so it is on or off for the
whole run. A site's table can keep that site quiet with `audio = false`:
its media are kept muted. A site cannot turn sound on in a run that
started without it.

## Media controls

In reader mode, each video and audio on the page gets a row of controls
under its alt text, read from the element itself: Play or Pause, Mute or
Unmute, a volume slider, and its time (`0:12 / 2:00`, or `live` for a
stream). While something plays, its state is read again every half
second.

![An audio element's controls, not ready, with sound off](../../media/tapes/noctiluca-reading/audio.png)

The controls say when the media is not ready yet, and, when sound is off,
"sound is off: --audio turns it on". (This screenshot replays a saved
page, which never plays, so its controls stay "not ready".)

The media keys work from anywhere on the page:

| Action | `vim` | `plain` |
|---|---|---|
| Play or pause | `p` | `Alt+P` |
| Mute or unmute | `Alt+M` | `Alt+M` |
| Volume up | `+` | `Alt+Up` |
| Volume down | `-` | `Alt+Down` |

They work on the video or audio that is playing, or else the first that is
ready. Volume moves ten points at a time, between 0 and 100%, and never
unmutes. A play you ask for runs as your own gesture, so the page does not
refuse it as autoplay. The F1 overlay says what each would do now ("Pause
the media"), and why it cannot run ("No video or audio on this page.").

In the projection, a video is its poster, or its frames while it plays,
and a page's own player controls are buttons like any other. `[` and `]`
(`Ctrl+Left`, `Ctrl+Right` in the plain keys) seek five seconds, and `F4`
freezes every moving picture.

## Images

In **reader mode**, still images are drawn as pictures. Noctiluca takes
each picture from Chrome's own pixels, after the page's text is shown, so
text never waits for pictures. A picture keeps about its size on the page
(8 by 18 CSS pixels a cell). Its alt text is read where the picture is
not drawn (`--images none`, a failed load), or under it with picture
descriptions on (`D`; see [reading](reading.md#pictures-and-their-descriptions)).

In **the projection**, an image is drawn over the box Chrome gave it (see
[Pictures and video](#pictures-and-video)). Images that load lazily load
as you scroll, as in a browser, and a picture partly in view shows the
part on screen.

A screen of the projection holds more of the page than Chrome's own
window does, so it can show a picture the page has not fetched yet: many
pages give a picture its address only when the browser comes near it.
Noctiluca notices a picture on screen (or on the screen under it) that
has no pixels, shows Chrome that part of the page for a moment, and puts
Chrome back where it was. The picture then loads and is drawn a moment
after its text; what you are reading does not move. A picture is asked
for this way twice at most: one whose load fails shows its alt text, and
one the page never fills stays an empty box, as before. With
`--images none`, while a video plays on screen, and in the pixel view,
nothing is asked for.

A picture Noctiluca cannot decode from its file (AVIF without the `avif`
feature, an SVG) is drawn from Chrome's own pixels of its box. For one
under Chrome's fold, Chrome is scrolled to it for the capture and put
back, in the same way: taken from a larger window instead, a page that
arranges itself by its window's size drew something else in the box.

A frame (an `iframe`, an `embed`) shows as its alt text in both views. A
canvas and an inline SVG drawing are drawn from Chrome's pixels in the
projection, and stay live (below); in reader mode they show as their alt
text, and a drawing's own words under it.

### Live drawings: canvases and SVG

A dial, a chart or a game drawn by a script is drawn again as it changes
(0.0.25), so a speed test's gauge moves rather than showing a grey box or
its first frame.

- **An inline `<svg>`** changes the page, so each reading sees it: when
  its content changed (an arc's dash, a needle's turn, a number), its
  picture is taken again from Chrome's pixels. The old picture stays on
  screen until the new one comes. Its own words (its `<text>`, the dial's
  `287.40 Mbps`) are read as its text: in reader mode under its name, in
  `--dump json` as `"text"`, and as its alt text when it has no other name
  (its `<title>` first).
- **A `<canvas>`** changes nothing a reading sees, so while it is on
  screen Noctiluca looks at its pixels: twice a second, then every two
  seconds once it has held still for ten looks. Only a look that changed
  sends the terminal a new picture, within the same byte budget as GIFs and
  video, starting in half blocks over SSH. A large canvas that changes at
  every look for two seconds is cut from Chrome's screencast, as a playing
  video is.
- **At most four canvases** are live at once, the ones on screen nearest
  the view; off screen, or frozen (`F4`), none is looked at. A canvas has
  no words of its own: its alt text is its `aria-label`.

| An image in reader mode, against a real Chrome | The same article in the projection (0.0.22) |
|---|---|
| ![The article's picture drawn as Kitty graphics](../../media/tapes/noctiluca-chrome/live-image.png) | ![The figure as a placeholder with its alt text](../../media/tapes/noctiluca-reading/article-projection.png) |

The recordings made over saved pages (every recording on these pages but
the real-Chrome one) draw each picture as a flat blue box: the replay
has no real pixels to show.

### How pictures reach your terminal

`--images MODE`, or `[media] images` in the config, chooses how:

| Mode | What you get |
|---|---|
| `auto` (the default; config only) | What your terminal says it has. Noctiluca asks it at start-up (below), and falls back on the environment's hints where it does not answer |
| `kitty` | The Kitty graphics protocol |
| `sixel` | Sixel |
| `iterm2` | iTerm2's inline images |
| `blocks` (or `ansi`) | Block characters, in colour, in any terminal: quadrants for pictures (two by two pixels a cell; half blocks with `[media] blocks = "half"`, and always for a picture in a line of text); quadrants or sextants for [the pixel view](#the-pixel-view) |
| `none` | No pictures: alt text only |

**A mode you name is obeyed.** `--images kitty` draws through Kitty
graphics whatever the terminal answered, in WezTerm, inside tmux and over
SSH: you know your terminal. It cannot add a feature the terminal lacks
(Kitty's pictures are placed with Unicode placeholders, which kitty and
Ghostty have), so a wrong mode shows nothing where pictures should be.

**Without one, the terminal is asked.** Before it takes the screen,
Noctiluca sends four questions and waits at most 0.4 seconds for the
answers: a Kitty graphics query, the terminal's name and version
(`XTVERSION`), its cell size in pixels, and its device attributes, which
every terminal answers and which end the wait. From the answers:

| The terminal answers | Pictures |
|---|---|
| The Kitty query, and names itself kitty or Ghostty | Kitty graphics |
| That it is iTerm2 or WezTerm | iTerm2's inline images (with Sixel to step down to, where listed) |
| Sixel in its device attributes (foot, xterm built with it, a tmux that has it, Windows Terminal 1.22 or later, VS Code's terminal with images on) | Sixel |
| The Kitty query, but is no terminal known to have placeholders, and lists no Sixel | Block characters. The header says why: `CELLS (… Kitty graphics without Unicode placeholders, no Sixel)` |
| Nothing but its device attributes | Block characters |
| Nothing at all | The environment's hints, as before (`TERM`, `TERM_PROGRAM`, `KITTY_WINDOW_ID`, `WT_SESSION`) |

`RICH_GRAPHICS`, `RICH_SIXEL` and `RICH_KITTY_PLACEHOLDERS` still win over
the answers. The header's address row names the protocol in use
(`PIXELS + KITTY`). The query is asked only from the foreground and only
when no input is waiting, as the cell-size query always was.

**On Windows too.** The questions go through the console, which passes
them to the terminal (ConPTY) or answers them itself, so Windows Terminal,
VS Code's terminal and the classic console are asked rather than guessed
at. The cell size they report is the size pictures are made for: Windows
Terminal scales Sixel to a 10 by 20 pixel cell whatever the font, and a
picture made for another size falls short of its cells or spills past
them. `WT_SESSION` alone is only a hint, and not one where `TERM_PROGRAM`
names another terminal: VS Code started from Windows Terminal inherits it.

**In VS Code's terminal**, pictures need its image support, which is off
by default: turn on `terminal.integrated.enableImages` in the settings,
then open a new terminal. VS Code then draws Sixel and iTerm2's inline
images, and answers that it has Sixel. On Windows, if it still answers
without Sixel, the console host in between is an older one: setting
`terminal.integrated.windowsUseConptyDll` to use the ConPTY that ships
with VS Code may help, and `--images sixel` (or `RICH_GRAPHICS=sixel`)
asks for Sixel whatever it answers.

Ghostty 1.4 supports native Kitty animation; older or unknown Ghostty versions
use software frame stepping. A byte budget falls back only through formats
known to be supported by the selected terminal. A site's table can turn
pictures off there with `images = false`.

## The pixel view

`Alt+X` (`view.pixels`), `--pixels` or `--view pixels` shows the page as
Chrome paints it, with the page model under it, so it is used as the text
views are. **It is the first view where the terminal moves pictures with
its text** (Kitty graphics with Unicode placeholders: kitty, Ghostty), and
one key away everywhere else; `Alt+X` goes to the projection and back.

| The terminal has | First view | The pixel view (`Alt+X`) is drawn in |
|---|---|---|
| Kitty graphics with placeholders | The pixel view | Real pixels, in row tiles: a scroll sends only the rows that came into view |
| iTerm2's inline images, or Sixel | The projection, with real pictures | Real pixels, in tiles: these protocols cannot move a picture already drawn, so a scroll draws the page again |
| No graphics | The projection, with pictures in quadrants | Block characters for colours and pictures, and **the page's text as terminal text** |

`[startup] view`, `--projection`, `--reader` or a site's `view` choose
another first view. The projection stays the first view where there are
no real pixels because it is text first: cheapest over a slow link, and
what a screen reader reads.

- **Noctiluca's keys work on the pixels.** `f` labels every link and
  control the view shows, where Chrome drew it; `/` finds text, scrolls
  to it and labels the match; `j`, `k`, `Space`, `G` and `g g` scroll the
  page by whole rows; `r` is still reader mode; `Tab` and `Enter` move
  and use the page's own focus.
- **Text is selected from the model.** Drag across the page: the text of
  every box the drag crosses is copied, and shown in place until `Esc`.
- **A field takes the keyboard.** Pick a text field with a hint or a
  click and keys go to the page (the status row says `page keys`) until
  `Esc`. Keys with Ctrl or Alt, and the F keys, stay Noctiluca's.
- **Only what changed is sent.** With Kitty graphics each frame is cut
  into tiles one cell row high, kept by the row of the document they
  show: scrolling three rows sends those three rows (and the rows at the
  view's edges), not the page. A caret or a spinner is one tile. Chrome's
  frames are asked for as PNG while the view shows, so two frames of the
  same pixels are the same bytes.
- **In the terminal's own pixels.** Where the terminal reports its cell
  size, Chrome paints the page at that density (the cell's width over the
  page's eight CSS pixels, 1 to 2), so text is sharp on a HiDPI terminal
  rather than stretched.
- **Within the byte budget.** A frame the [budget](#images) has no room
  for waits, and the newest one waiting is shown as soon as it has: the
  view never rests on a stale frame. The budget counts the bytes the
  tiles really cost.
- **In block characters, text stays text.** Without a graphics protocol
  the frame is drawn in quadrants (two by two pixels a cell;
  `[media] blocks = "sextants"` for two by three where the terminal or
  font has Unicode 13's sextants, `"half"` for half blocks), which shows
  the page's colours, bars and pictures. Text drawn that way cannot be
  read, so each block of the page's text is written as terminal text
  where Chrome drew it, in its own colour on the colour the frame has
  under it. A list's bullets and numbers are written too, before their
  items. Lines closer together than a cell is tall are kept apart, so
  none is lost.
- **Small marks stay marks.** The frame for block characters is half the
  page's size, and a thin mark on a flat ground (a bullet drawn as a
  picture, a rule a pixel high, an icon's stroke) is drawn in its own ink
  rather than averaged into a tint of the ground. Beside written text the
  cells are averaged, so a word's own picture does not stand beside it.
- **Only what the browser painted is written.** A box of the page's
  text is written where the frame shows ink in its place. Text the page
  hides, or that lies under something else, leaves the frame one flat
  colour there, and is left out.
- **In block characters, a meter is a bar.** What the page states as a
  value in a range (`<meter>`, `<progress>`, `role=meter` or
  `role=progressbar` with its values) is drawn as a bar of cells on its
  row: its label where its line starts, the bar lit to its value, then
  what it reads, the page's own words for it, a share for a range of 0
  to 1 or 0 to 100 (`36%`), and otherwise its value and its range
  (`8 of 10`, `40 (20 to 80)`). A `<meter>` is green, yellow or red by
  its bands, as a browser draws it. It follows the page as it moves. A
  canvas stays a picture, in cells, redrawn as it changes.

### Theatre mode

`F` (`media.theatre`; `F11` in the plain preset) makes the video the media
keys work on fill the page area, with its shape kept, in whichever way the
view is drawn; `F` or `Esc` goes back to the view it was entered from. The
status rows show the media's state and its keys (`p` play or pause,
`[`/`]` seek, `Alt+M` mute, `F` theatre) while a page has media.

What it costs, measured by the crate's benchmark
(`cargo test -p noctiluca --test pixels benchmark -- --nocapture`) on a
synthetic text page in 100 by 36 cells, through Kitty, against a budget
of 4 MB a second:

| Case | Whole frames: bytes a frame | 8 x 4 tiles: bytes a frame | Row tiles: bytes a frame |
|---|---|---|---|
| Scrolling, three rows a frame | 2.46 MB | 94 kB | 7.6 kB |
| A caret blinking on a still page | 2.46 MB | 0.8 kB | one tile |

And on real pages, in a terminal answering as kitty with 10 by 20 pixel
cells (release build, 120 by 40): a line scroll (`j`, three rows) on a
news front page with a pinned header sends 115 to 330 kB and shows 50 to
190 ms after the key (it was a whole frame of 1.0 to 1.3 MB, 0.5 to 0.9
seconds); on a text page, about 130 kB in 70 ms; a page down, 0.4 to
0.7 MB in about 0.2 seconds. A playing stream in the view runs at about
15 frames a second with no gap over 170 ms. Through Sixel or iTerm2 a
scroll of a text page is about 400 kB, 110 to 140 ms.


Terminal cell dimensions are measured at session startup and on resize when
reported by the terminal. If they are unavailable, picture rendering uses
8×16 pixels per cell. Physical cell dimensions affect raster fitting, while
Noctiluca's separate CSS-to-cell projection calibration remains 8×18.

Framework users can run the independent `metric_pictures` example with
`cargo run -p rs-rich-intuituive --features art --example metric_pictures --
kitty 8x16 cover left change`. It changes metrics with the same picture and
cell grid; `clip` shows a scrolled portion, and `cells`, `iterm`, and `sixel`
select the fallback or another protocol. For programmatic use,
`Driver::set_cell_pixels` updates metrics and `intuituive::cell_pixels()`
provides the reactive value. Existing placement sources can ignore metrics;
`PlacementSource::placements_with_metrics` lets sources use them.

`overlay` covers the left half of the framework example with a dialog; `restore`
dismisses it. Stock `Picture::lines` / `picture_of` now preserve rectangular
native image fragments around covered cells. Fitting and anchoring happen before
cropping, using the measured physical cell size. Older hand-written `PictureTag`
styles without source-column metadata retain conservative whole-width clipping.

Sixel/iTerm overlays clear the accepted rectangle to `ImageView.background`
(or the terminal default) before drawing transparent native pixels. This avoids
half-block fallback colors showing through alpha; cells rejected by the encoder
or fragment budget keep their fallback. This does not reconstruct arbitrary
previous layers. Sixel has binary alpha and a limited palette; iTerm preserves
PNG alpha. Encoder/recorder tests are separate from native-terminal verification.

Overlay work is bounded to 32 rectangles per image instance and 128 per frame;
over-budget shapes retain cells. The encoding cache keeps at most 128 entries
and 16 MiB of escape data. Kitty placeholders crop in cells and reuse an unchanged
retained upload when moved. Removal followed by reappearance uploads again.
Simultaneous different fits of one Kitty picture still share an upload id; data
reuse is conservatively disabled for observed conflicting variants. Use distinct
`Picture`s for simultaneous independently fitted Kitty views.
