# What works today and what's next

Noctiluca grows in phases, each unlocked by what people use a browser in a
terminal for. The phases and their tests are in
[the design note](../../design/browser.md#phases). This page says what the
0.0.22 to 0.0.27 releases have, what 0.1.0 and 0.1.1 add, and what comes
next.

## In 0.1.2 (in progress): faults carried from 0.1.1

From [0.1.1's known limits](../../releases/0.1.1.md#known-limits), checked
on live pages and on hand-written fixtures.

| Works | Notes |
|---|---|
| Question-and-answer threads | The next answer and its vote column start under the last answer's comments, never on the same rows, whether the avatars drew or failed to load; each comment's avatar is beside its own comment; a code block's toolbar stays on its code. Done (`qa-thread.html`) |
| Floated pictures | A picture floated left or right (a docs page's mascot) is a float: the text and lists after it run beside it, with no blank rows held open under it. Done (`float-list.html`) |
| Bars' pictures | A sticky header's logo and icons are taken where the header is painted, so they are not lost once the page is scrolled; a small icon is its ink on the bar's colour, not a grey box, on the bar's row. Done (`small-icons.html`) |
| Code hosts' diffs | Added and removed lines are on their green and red tints across the whole row, translucent ones laid over the table's ground, darkened on a dark terminal; each line is on the row under the line before it, with no blank row after every third, and keeps its indent, whether or not it has a `+` or `-`; a line too long for its row continues under its own text. Done (`diff-table.html`, `diff-rows.html`; checked on a live commit page) |
| Card titles | Badges at the right of a card's title are on the title's row, not a row above or under it. Done (`card-badges.html`) |
| Lists | Items Chrome sets 24 px apart are on consecutive rows, with no blank row every third item; so are an evenly spaced list's items set up to most of a row apart (a contents list's links 28 or 32 px apart); product grids and cards built of list items unchanged. Done (`list-24.html`, `contents-list.html`; seen on a live reference page) |
| Small icons | In cells, a small drawing standing alone with a short name reads as that name, its own or the link's or label's that wraps it alone: a guide rail collapsed to its icons reads `Home`, `Shorts`, `Subscri…`, a code host's logo `Homepage`, a tick after a channel `Verified`. Nothing around it moves. Graphics protocols draw the icon. Done (`guide-rail.html`, `small-icons.html`; seen on a live video site and code host) |
| Counts | A count's icon reads as the word its link is named with: `forks 277 • stars 768` on a repository list, `comments 173` on a byline, where the link's name starts with the number it shows; a row grown longer than its card wraps under the card's left edge, not out to the left of it. Done (`count-icons.html`, `count-row-card.html`; seen on a live repository list) |
| Consent boxes | A non-modal box fixed in a corner at the view's bottom (a cookie box) floats over the page, which keeps its adaptations: no rows of blank between a question's text and its code while the box is up. Done (`corner-box.html`; seen on a live question page) |
| Code toolbars | A code block's toolbar stays on the row over its code when the page's sidebar folds away and the article moves. Done (`code-toolbar.html`) |
| Pictures under Chrome's fold | A page that gives a picture its source only near the browser's viewport (a results page's thumbnails, a shelf further down) no longer leaves grey boxes on a screen that reaches under that viewport's fold: Chrome is shown the place for a moment and put back, the picture loads, and the reading position does not move. A picture whose load fails ends as its name, one the page never gives a source as its box, each after two looks at most. Chrome's pixels of a picture are taken with the page scrolled to it, not from a larger window: a shelf the page lays out for its window keeps its columns (a thumbnail was parts of two cards and the page's white) and is not rebuilt and captured without end. Not with pictures off. Done (`lazy-shelf.html`; seen on a live video site) |

### Known limits in 0.1.2 so far

- **Small pictures in cells:** an icon with no name anywhere (its own,
  or a link's or label's round it alone), or a small photo, is still a
  partial block in its ink: too few pixels to draw it. An icon's name
  longer than the cells free after it is cut (`Subscri…`). Kitty, iTerm2
  and Sixel draw them.
- **A video site, seen live this time** (no bot check): the guide rail's
  entries read as their names; a "4K" badge under a result's description
  is on a row of its own because the page puts it there. Not yet done: a
  shelf's menu buttons, icon buttons named in words (`[More actions]`),
  stand over the next card's title (drawn as their glyph wherever a box
  is close after them, a bar's `[Settings]` became `[⚙]` too: dropped).
- **Pictures loaded late:** a picture under Chrome's fold comes a moment
  after its text (the view rests a third of a second first, then the
  page fetches it). One whose placeholder is itself a picture (a blurred
  preview), or a background picture set by a script, is not known to be
  waiting and still loads only when the page is scrolled to it. None
  are asked for while a video plays in view or in the pixel view; a
  picture taken from Chrome's pixels under its fold then is still taken
  from a larger window, and can be the wrong part of a page that
  arranges itself by its window. The page sees these looks as scrolls
  down and back: one that counts how far it was read counts them.
- **A wrapped row of counts:** its last separator stands apart, and a
  date after it takes a row of its own.
- **Still as in 0.1.1:** a sticky ad slot over a picture's capture;
  link and heading underlines and table captions in block cells; an
  article's video with no poster; a video drawn pixelated on its watch
  page.

## In 0.1.1 (Noctiluca 0.1.1): the projection overhaul

From an audit of 0.1.0 on real sites. Checked on snapshots of the live
pages (BBC News front page and an article, The Guardian's front page and
an article, Hacker News, MDN, YouTube search, Twitch's front page) taken
on 20 December 2026 and replayed with no browser, at 80, 120 and 200
columns, and on a fixture for Wikipedia's layout.

| Works | Notes |
|---|---|
| Search boxes with suggestions | A combo box you type in (YouTube's search box, any autocomplete) is a text field, not a select with no options. Done |
| Popups | The keys that quit and that open the address bar work inside every popup, whatever it holds. Done |
| Front pages | A grid Chrome fitted stays as Chrome arranged it (BBC News's lead at 120 columns); a carousel is cards with a pager, not run-on text (The Guardian's highlights and its lead slideshow); no `Image:` line under each picture. Done |
| Right edge | The page's text has every column but the scroll bar's: no letter is lost under the bar. Done |
| Whole words | A word is not broken over rows while the screen has room (`Subscriptions`, a channel's name). Done |
| Floats | Text runs beside an infobox or a thumbnail and goes on under it; every section heading keeps its text; the infobox's picture is a picture. Done, on a fixture: Wikipedia itself was not reachable |
| Links and colours | Only links in running text are underlined; a bar or a button keeps the page's own saturated ground (Hacker News's orange bar); pages are asked for the terminal's colour scheme. Done |
| Reader mode | Shows the article alone, headline first, in an 80-cell column; the status row says when a page has one. Hacker News reads as lines, not a ruled grid. Done |
| Interaction, from a walk of real sites | A select applies only on Enter (the arrows show an option; Esc puts the page's back); a hint label typed as the page is replaced is swallowed, not run as other keys; find and the address box start with their text selected, so typing replaces it; a rich text editor (ProseMirror's box, CodeMirror's hidden textarea) is a field to type a draft in. Done, on fixtures: Stack Overflow's answer form was not posted to |

### Known limits in 0.1.1

- **Not yet done from the audit:** tabs, history search and session
  restore; a three-row chrome with a tab row; opening article pages in
  reader mode by default; a heading hierarchy beyond an underlined `h1`
  and bold for the rest; Twitch chat's badges as single glyphs.
- **Grounds** colour the text's cells, not the whole bar: the gaps
  between a bar's boxes keep the terminal's ground.
- **Inside a line of text**, a badge's own ground is not carried.
- **A float declared after its paragraph starts** is placed under that
  paragraph, in rows of its own.
- **Reddit, Google and Speedtest** were not reachable where this was
  checked, and have no new fixture.

## In 0.1.0 (Noctiluca 0.1.0): busy pages

Measured in [Noctiluca's video and readings](../../design/noctiluca-youtube-perf.md#busy-live-pages-010).

| Works | Notes |
|---|---|
| Video beside a busy chat | No pause over half a second on a busy Twitch channel, in Kitty and half blocks, at 24 frames a second (pauses of 1 to 2 s, 3 to 7 times in 75 s, before): stills of the chat's new pictures wait for the frames. Done |
| Reference pages | Rows a main column leaves blank beside a sticky sidebar (a table of contents, an ad) collapse to one, as rows blank in every column did (#786): MDN at 120 columns no longer has runs of 6 to 8 blank rows on most screens. Done |
| Reflow across sites | Links laid out as blocks each take a line, and a button whose face is wider than its box moves the trail after it along its row instead of pushing it under (#880: MDN's breadcrumbs at 120 columns). A short text wider than its box (BBC News's `3 hrs ago`) moves what follows it on its line; a line too long for its row moves left into free cells (Wikipedia's header links) or flows onto the next row in order (MDN's header at 80 columns). Done |
| Sticky sidebars | A sticky sidebar's text wraps in the sidebar rather than running across the main column, which pushed MDN's code a screen down when read scrolled (#786). Done |
| Code editors | A code editor's lines (CodeMirror, MDN's *Try it*) are drawn one a row, in the example's column, not as one cut row. Done |

### Known limits in 0.1.0

- **Code editors' line numbers** keep Chrome's spacing: on MDN at 120
  columns they drift from the lines after the first (Chrome spaces the
  lines 1.24 rows apart), and at 80 columns the editor is a row under its
  first number, its longest line reaching under the Reset button Chrome
  draws over its top right.
- **Page dialogs (#879)** use the shared popup, bounded and scrolled; the
  Speedtest privacy dialog has not been reviewed again.
- **Also seen, as in 0.0.27:** the reader view starts with the page's
  header.

## In 0.0.27 (Noctiluca 0.0.6): smooth video, a browser that recovers

Measured in [the 0.0.27 findings](../../design/noctiluca-0027-findings.md#after-the-fixes-a-release-build-2026-11-18)
and [the real-site check](../../releases/0.0.27.md#noctiluca-on-real-sites).

| Works | Notes |
|---|---|
| Smooth video | Kitty's frame intervals have a p95 of 44.9 ms on the watch page with a release build; no frame blanks its region in any protocol. Done |
| Live streams | A player's overlay frame no longer hides its video (#890); a busy channel plays for minutes. Done |
| The browser recovers | Chrome exiting or a page crashing is said once, with the key that restarts or reloads it. Done |
| Media keys and live chat | Never a source-less `<video>` (#889); the chat log keeps taking lines (#891) and `{` holds it (#892). Done |
| Shops and chat | Native ratings, grids that push what follows down, and the `badge-text`, `one-row-bars` and `fold-labels` adaptations. Done |

### Known limits in 0.0.27

- **Busy live pages** pause for 1 to 2.5 s now and then; the frames come
  back by themselves.
- **Headless Chrome** can leave a video at its first seconds (Commons'
  *Big Buck Bunny* player, one run in three played); Noctiluca's keys
  wait on it.
- **Chat badges** read as their names, which makes a busy chat wordy;
  `--adapt=-badge-text` draws them as pictures.
- **Also seen, as in 0.0.26:** CodeMirror examples read as one line; the
  reader view starts with the page's header.

## In 0.0.26 (Noctiluca 0.0.5): steady video, sound on

Measured in [Noctiluca's video and readings](../../design/noctiluca-youtube-perf.md).

| Works | Notes |
|---|---|
| Video on a page that keeps changing | About 24 frames a second where a ticking clock or progress bar held it to about one: readings the page asks for wait, frames go on meanwhile, and the screencast covers only the playing region. Done |
| iTerm2 video | Passes #883's qualification gate 3 of 3 runs, with Kitty and ANSI. Done |
| Sound | On by default when Noctiluca runs on your machine; off over SSH unless `--audio`; `--mute` turns it off. Done |
| One trace | `NOCTILUCA_TRACE=FILE` writes the pipeline's timings as JSON lines; nothing goes to stderr. Done |
| Hints while the viewport settles | An action waits up to a second for a reading Chrome refuses for a moment. Done |

### Known limits in 0.0.26

From the [real-site check](../../releases/0.0.26.md#noctiluca-on-real-sites)
of 2026-11-10; each was also seen on 0.0.25 or not checked there:

- **Media keys** can pick a page's `<video>` with no source after a pause
  ([#889](https://github.com/buchochelliq-labs/rs-rich-cli/issues/889)).
- **A busy live stream** can stop drawing after 12 to 25 s while the status
  line says it plays
  ([#890](https://github.com/buchochelliq-labs/rs-rich-cli/issues/890)).
- **A live chat log** can stop taking new lines
  ([#891](https://github.com/buchochelliq-labs/rs-rich-cli/issues/891)),
  and `{` blanks it instead of holding it
  ([#892](https://github.com/buchochelliq-labs/rs-rich-cli/issues/892)).
- **Sixel and iTerm2** still redraw pictures that only moved on scroll
  ([#884](https://github.com/buchochelliq-labs/rs-rich-cli/issues/884));
  Kitty does not.
- **Also seen:** CodeMirror examples read as one line; in-page links do
  not scroll; chat badges are drawn as alt text; stacked toasts overlap.

## In 0.0.25 (Noctiluca 0.0.4): real sites, second pass

Planned in
[Noctiluca on real sites, second pass](../../design/noctiluca-real-sites-2.md)
for search, shop, speed-test, video and streaming pages; what each change
does for which site is on [Noctiluca on real sites](real-sites.md#the-second-pass-0025).

| Works | Notes |
|---|---|
| Live drawings | A `<canvas>` is drawn and captured again while it changes; an inline SVG is captured again when it changes, and its `<text>` is read as text. Done |
| Failed navigations | The address bar keeps the address asked for, with a line saying what failed, the error code and the reload key. Done |
| Meters, progress and ratings as native controls | Drawn with intuiTUIve's bar, dial and rating, read again at every reading. Done |
| Pinned and docked layers, badges over pictures, shelves as carousels | Top bars pinned, bottom bars docked, paint order, badges in their picture's cells; a sideways shelf pages with `<` and `>`. Done |
| Prices, icon buttons, hover-only controls, placeholders | Screen-reader twins, icon glyphs, right-edge controls shortened, lazy thumbnails' placeholders. Done |
| Windows | The control socket over a named pipe. Done |

### Known limits in 0.0.25

- **Checked on fixtures, not the live sites,** for Google, speedtest.net
  and Amazon, which could not be reached from the checking machine;
  YouTube and Twitch were checked live before the changes, and the
  recorded pictures on [real sites](real-sites.md) are still 0.0.23's.
- **Live canvases cost bytes:** at most four are captured at once,
  nearest the view, within the byte budget; off screen or frozen (`F4`),
  none is.
- **A failed navigation from a link** (rather than an address you typed
  or opened) shows the address Chrome's history keeps for it, which after
  a redirect is where it was sent, not the link's own.
- **The reload key in the error line** is named as the default keymap's
  (`R`), even when it is rebound.
- **A shelf pages with `<` and `>` only:** not yet with Shift+wheel or
  clicks on its `‹ ›`, and a page's own Previous and Next buttons are not
  folded into the strip (0.1.0 or later).

## In 0.0.24 (Noctiluca 0.0.3)

Published on 2026-11-03 (with the rest of 0.0.24's items in
[the plan](../../plans/0.0.24.md)):

| Works | Notes |
|---|---|
| Scripts and coding agents | `--control` and `--read-only`; `noctiluca ls` and `noctiluca action` (open, snapshot with control ids, click, type, key, scroll, find, back, forward); `Ctrl+G` sends a picked element to the clipboard or an agent's pane. On Windows too, over a named pipe (0.0.25). See [Scripts and coding agents](agents.md) |
| The pixel view | `Alt+X` or `--pixels`: the page as Chrome paints it, with the model under it (hints, find, scrolling by rows, text selection, typing in fields). The first view with Kitty graphics since 0.1.1; in Sixel, iTerm2 and block characters too. See [the pixel view](media.md#the-pixel-view) |

Known limits: `click`
takes an id or an accessible name, not a CSS selector; nothing records an
agent's actions beyond the status bar.

## In 0.0.23 (Noctiluca 0.0.2): pictures, video and live logs

| Works | Notes |
|---|---|
| Pictures in the projection | From the page's own files, where the page puts them, in Kitty, Sixel, iTerm2 or half blocks; small pictures in their line of text; an `Image:` caption under one with none |
| Animated GIFs | Moving within a byte budget, stepping down when it is short; Kitty plays them itself; `F4` freezes them |
| Video | Its poster with a play mark, then its frames in its region while it plays on screen; play, pause, seek and mute; the media state in the status bar |
| Live logs | A chat or log follows its newest entries, read without reading the page again, and holds still when scrolled up |
| Terminal adaptations | Named generic rules, each switched off with `[adapt]` or `--adapt`; `a` for the faithful projection, `?` for the about page |
| Long pages | Only the rows near the view are built; lazy images and endless feeds load as you scroll |

### Known limits in 0.0.23

- **One tab.**
- **No fixed or sticky layer** and no paint order in the projection
  (planned for 0.0.25).
- **A frame** shows as its alt text. (A canvas and an inline SVG drawing
  are drawn, and stay live, from 0.0.25.)
- **The byte budget starts as a guess** (4 MB a second, 256 kB over
  SSH), then follows the rate your terminal takes output at once measured
  (lowered to it, and on this machine raised to it, up to 32 MB a
  second), unless `[media] bandwidth` sets it. A site's `fps` is read but not
  applied.

### Checking on real sites

The tests run on the crate's own pages. Before a release, someone also
opens five kinds of real site by hand, in Kitty or WezTerm and in a
terminal with half blocks only, and notes what they see. Each row says
what to look at; the limits below the table are expected, not bugs.
[Noctiluca on real sites](real-sites.md) shows one such check, recorded.

| Site | What to look at |
|---|---|
| A news site's front page and one article | Pictures where the page puts them, captions, headings and reading order; reader mode (`r`) on the article; scrolling down a long front page loads more |
| A video site's watch page | The poster with its play mark, then frames while it plays; play, pause, seek and mute; the media state in the status bar; the comments below |
| A live stream with chat | The video, and the chat followed as a live log: new lines appear, small badges and emotes in their line, and it holds still when scrolled up (`{`, `}`) |
| A docs site | Code blocks, tables and nested lists; the sidebar's links through hints (`f`); find in page (`/`); back and forward |
| A forum thread and its reply form | Quotes and avatars; the reply box takes a draft and asks before it sends; a search field and a select; nothing is sent by the check itself |

Expected limits on real sites:

- **Logged-out walls.** "Confirm you're not a bot", a sign-in wall or a
  cookie wall can stop a page. Noctiluca never tries to get past them;
  note the wall and move on.
- **DRM never plays.** A protected video shows its poster and nothing
  else, and always will.
- **A frame** shows as its alt text.
- **Logs and chats** that a page fills in with a canvas, or in a frame,
  are not followed.

## In 0.0.22 (Noctiluca 0.0.1): the reader phase

| Works | Notes |
|---|---|
| Reading pages | Headings, paragraphs, nested lists, quotes, code and tables, in reading order, with hidden text left out |
| Two views | The projection (Chrome's layout in cells, the default) and reader mode (`r`); a raster view for debugging |
| Going places | The address bar, keywords, search, link hints, back and forward, reload, bookmarks, find in page |
| First forms | Fields with a draft and a guarded commit, password fields never read, check boxes, radios, switches, selects, sliders, buttons |
| Keys | Two presets, rebinding by action id, per-site keys bound from inside the app, the live F1 overlay |
| Still images | As pictures in **reader mode only** (Kitty, Sixel, iTerm2, or half blocks); the projection shows a placeholder with the alt text |
| Sound | On by default on your own machine, off over SSH unless `--audio`; played where Chrome runs; play, pause, mute and volume for each video and audio |
| Scripts and CI | `--dump text`, `ax` or `json`, `--no-js` |
| Safety | Chrome's sandbox always on, page text cleaned, downloads refused, a temporary profile, removed on the way out, unless you keep one |

Each item is tested: the model, layout, config and app tests run on
Chrome's saved snapshots of the crate's test pages, and the live tests run
the same pages through a real Chrome in CI.

### Known limits

- **Eight loaded tabs.** More tabs than that are kept as addresses and
  open again when shown.
- **The projection is rough:** no fixed or sticky layer, no paint order.
- **No pictures in the projection**, no animated GIFs (a still frame in
  reader mode), and no video frames (a video's sound plays). All three
  came in 0.0.23.
- **`--fps` and `fps` are read but change nothing yet** (they cap moving
  pictures since 0.0.23).
- **Downloads are refused**, with no switch to allow them.
- **A binding cannot start from a link hint** or the focused element; the
  `Ctrl+K` picker lists the same elements.

## Planned

**Later, without a date yet:**

- **Forms and tables.** Every widget through the guarded commit, with
  conflicts caught; wide and long tables that scroll with their headers
  kept; signing in to a form.
- **Layout.** A raster view from Chrome's screencast. (Pinned headers
  and a canvas as a live region inside projected text are in 0.0.25.)
- **Tabs**, once rs-rich-embed drives several pages.
- **Automation, further.** Recorded scripts that replay a session's
  agent actions, CSS selectors as targets, and a log of what an agent
  did.

## Never

DRM playback, extensions, getting past bot checks, CAPTCHAs or sign-in
walls, changing browser policy, or sending messages for you.
