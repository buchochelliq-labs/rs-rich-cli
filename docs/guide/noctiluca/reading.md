# Reading and moving around

Noctiluca shows a page as text in one of two views, the projection and
reader mode, and you move through it with keys. (A third,
[the pixel view](media.md#the-pixel-view), draws the page as Chrome paints
it and takes the same keys; it is the first view in a terminal with Kitty
graphics, where `Alt+X` brings the projection.) This page covers the views, scrolling, link hints, find, history,
bookmarks and the F1 overlay. The keys here are the default `vim` set;
[Going places and keys](keys.md#every-action-and-its-keys) has the
`plain` set too.

<div class="tape-player" data-cast="../../../media/tapes/noctiluca-reading/noctiluca-reading.cast" data-poster="npt:0:3">
  <img src="../../media/tapes/noctiluca-reading/noctiluca-reading.gif" alt="Noctiluca showing a two-column page in the projection, an article in the projection and in reader mode, and finding a word">
</div>

## The projection

The projection is the first view where the terminal has no Kitty
graphics, and `Alt+X` away where it has. Chrome lays the page out at your
terminal's size (each cell stands for 8 by 18 CSS pixels), and Noctiluca
puts each box of text at Chrome's place for it, snapped to cells, with its
text rewrapped to its width. A column that grows pushes down what is
under it, never what is beside it, so two-column and flex layouts stay
side by side.

| A two-column page | An article with a header, a figure and an aside |
|---|---|
| ![A page whose two sections sit side by side](../../media/tapes/noctiluca-reading/two-columns.png) | ![A news article in the projection](../../media/tapes/noctiluca-reading/article-projection.png) |

In the projection, controls show as faces: `[Ada_]` for a field,
`[ ] Send news` for a check box, `‹First mirror ▾›` for a select,
`[ Send ]` for a button. Use one with its [link hint](#link-hints).
Images, videos, canvases and frames show as a placeholder box with their
alt text.

### Links, grounds, floats and whole words

- A link is underlined, in your terminal's link colour, only in running
  text. A link that is its whole block (a card's headline, a story's
  title, a menu's entry) keeps its block's weight and the page's colour,
  as a browser draws it. Hints (`f`) and clicks reach both, and the link
  under the pointer takes the link colour and an underline, so a
  headline shows as the link it is.
- A bar or a button the page paints in a saturated colour keeps that
  colour as its ground (see [`page-colors`](adaptations.md)).
- Text runs beside a floated box (an infobox, a thumbnail) and goes on
  at the whole width under it, so a section's heading keeps its text
  (see [`floats`](adaptations.md)).
- A word is not broken over rows while the screen has room for it (see
  [`whole-words`](adaptations.md)), and the page's text has every column
  but the last, which is the scroll bar's.
- A picture's alt text stands in its box until the picture is drawn over
  it. There is no `Image:` line under a picture unless you switch
  picture descriptions on (`D`, or `Alt+D` in the plain keys: the
  [`captions`](adaptations.md) adaptation).
- Pages are asked for your terminal's colour scheme
  (`prefers-color-scheme`): dark unless `COLORFGBG` says the terminal is
  light.

### Code, rows of chips and what a page hides

- Code keeps the page's highlighting colours, its indent and its lines.
  A code view built of lines of its own (a code host's file view, a
  diff) reads as code: each line beside its number, a row a line, and a
  diff's `+` and `-` markers in place. Words the page's style sheet adds
  (a line number, a separator dot, the brackets round an `edit` link)
  are read as the text they are; an icon font's glyphs are not.
- A row of chips (a nav's links, tags, a facts row, pill buttons) stays
  one line, as the page has it, not one piece under another.
- What a closed `<details>` holds past its summary is not shown until
  it is opened, as a browser shows it.
- Inline code padded by the page keeps its punctuation close:
  `(config.toml)`, not `( config.toml )`.
- A page that writes the heading you are reading into its address (a
  docs site's `#section`) stays where you read it; a link to a place in
  the page (`#usage`) takes you there.

### Top bars, bottom bars and layers

A page's own layers are kept apart from its flow:

- **Top bars** (a header fixed or sticky at the top of the page) are
  pinned: drawn above the page, and they stay when you scroll. A bar
  taller than a quarter of the screen scrolls with the page instead.
- **Bottom bars** fixed to the screen (a cookie banner, a "join" bar, a
  floating chat button) are docked: drawn under the page, just above the
  status bar, at most a quarter of the screen, never in the middle of the
  page. Use their buttons with a hint, as anywhere else.
- **Sticky boxes** further down the page sit at their own place in it,
  not where they were stuck when the page was read.
- **What a box covers.** A part of the page an opaque box is painted over
  (a player's hidden error panel under a notice) is not drawn, as in a
  browser. A see-through box covers nothing.
- **Badges on pictures.** A short text over a picture (a video's
  duration, LIVE, a viewer count, a price tag) is drawn in the picture's
  cells where the page puts it, not pushed under it. A picture laid over
  a player (its offline art) is in the player's frames already and takes
  none of its rows.
- **Right-edge controls.** A run of buttons at the right of a top bar
  that needs more cells than it has moves left, then shortens its faces
  (`[Sign…]`), rather than being cut by the screen.

Nonmodal source popups have their own scroll pane. `Tab` and `Shift+Tab` move focus
between the page, the popup pane and its visible controls. Starting with
the page focused and one popup whose controls are below the screen, press
`Tab` once, then `PageDown` until the controls appear. `Tab` alone changes
focus without scrolling. `PageDown`, `PageUp` and the arrow keys scroll
the focused pane; the other pane keeps its place. Press `f` and type a
visible control's hint to use it. A nonmodal popup also lets you return
to the page with `Shift+Tab` from its scroll pane and use outside controls.

A page that fits in two screens is read where it starts: Noctiluca does
not scroll Chrome to its bottom to look for more, as it does for a long
page or a feed.

The projection is still rough on some pages. Reader mode is one key away.

## Reader mode

Press `r` to switch between the projection and reader mode, or start in
it with `--reader`. Reader mode drops the layout and keeps the content,
in reading order, in one column: headings, paragraphs, nested lists,
quotes, code, tables, images and the page's controls. Text the page hides
is left out.

When the page has an article, reader mode shows the article alone: its
headline first, then its text and pictures, without the site's menus,
sidebars and footer. The article is the page's `<article>` when that
holds an article's worth of prose and most of what the main part says,
else its main part (`<main>`) when that is not mostly links. A front
page, a list or an app has no article, and reader mode shows the whole
page. In the projection, the status row says when a page has an article
(`article: r reads it`). To read the whole page in reader mode, switch
the adaptations off with `a`.

The column is at most 80 cells wide, centred in a wider window. A table
with no header whose rows leave cells empty (a list laid out as a table,
as Hacker News is) reads as lines, a short first cell in front.

![The article in reader mode, its picture drawn with its caption under it](../../media/tapes/noctiluca-reading/article-reader.png)

### Pictures and their descriptions

A picture's alt text is for when the picture cannot be drawn. In reader
mode a picture that is drawn has no line under it; with `--images none`,
or when its load fails, its alt text is read in its place
(`image: Women in the crowd…`). A picture with no alt text says nothing,
an icon (a few cells, a badge) never gets a line, and a caption that says
what the alt text says is read once, as the caption. A credit an alt text
repeats (an agency's name laid over the picture) is read once, dimmed,
under the caption.

Press `D` (`Alt+D` in the plain keys, or *Picture descriptions* in F1)
to read the alt text under every drawn picture too, in reader mode and
the projection; the status row says `picture descriptions: on`. The
choice is saved in the config file's `[adapt]` table as
`captions = true`, so it lasts; press `D` again to switch it off.

In reader mode, a page's controls are live intuiTUIve widgets in the
column (see [Forms and controls](forms.md)), still images are drawn as
pictures (see [Pictures, video and sound](media.md#images)), and each video and
audio gets play, mute and volume controls.

A site's config table can choose its view (`view = "reader"`), so a site
you always read opens in reader mode. See
[Configuration](config.md#site-per-site-settings).

There is a third view, `--raster`: the page as Chrome paints it, in half
blocks. It is for debugging, has its own address bar, and quits with
`Ctrl+Q`. `r` does not switch to it.

## Scrolling

| Keys | Moves |
|---|---|
| `j`, `↓` | One row down |
| `k`, `↑` | One row up |
| `Space`, `PageDown`, `Ctrl+D` | A page down |
| `PageUp`, `Ctrl+U` | A page up |
| `g g` | To the top |
| `G` | To the bottom |

Both text views build only the rows near the screen, so a long page
scrolls as fast as a short one, with no row limit. Chrome's own scroll
follows yours: a few rows move it by a turn of the wheel, a jump (`G`,
`g g`, find) by a scroll to the place. So a page's lazy images load and
an infinite feed keeps loading. Near the end of what was read, Noctiluca
scrolls Chrome to its bottom and reads the page again once it changes.
When the page grows above what you are reading, your place stays put.

Pictures load as you reach them, as in a browser, and a picture partly
on screen shows the part in view (Sixel and iTerm2 included).

A page too long to read whole (more than 20,000 blocks) says
"page cut" in the status line.

### Shelves

A **shelf** is a box that scrolls sideways over a row of alike items: a
shop's "Customers also viewed", a row of videos, a row of live channels.
Noctiluca finds one from what the page lays out, never from the site: a
box whose `overflow-x` is `auto` or `scroll`, wider inside than out,
holding three or more items of one kind side by side. The projection
draws the items in its box, as Chrome shows them, and under it a strip
that says where it is, intuiTUIve's carousel's arrows and count:

```text
 ░░░░░░░░░░░░░░░░░░  ░░░░░░░░░░░░░░░░░░ ░░░░░░░░░░░░░░░░░░
 Image: Kettle       Image: Tea tin     Image: Mug set
 1. Kettle descaler  2. Tea tin with    3. Mug set of 4
 $8.99               seal $12.50        $21.00
‹                     1–3 of 6                           ›
```

`>` pages the shelf in view on and `<` back (`shelf.next` and
`shelf.previous`): Chrome scrolls the page's own box sideways by what the
screen shows, so the next items come into it and a shelf that loads its
items as they come into view loads them, and the page is read again. At
an end, the status line says so. The strip is the
[`shelves`](adaptations.md#terminal-adaptations) adaptation; off, the
items in view still show, with no strip.

## Link hints

Press `f`. Every link and every control on the page that is not disabled
gets a short label of home-row letters. Type a label to use it:

- a link, a button, a check box, a switch, a radio, a tab or a menu item
  is clicked, with a real mouse click in Chrome;
- a field, a select or a slider gets its widget: focused in reader mode,
  or in a box over the page in the projection (Esc closes the box).

A click with the mouse on a link or a control does the same as its label.
A click on a picture, a canvas, a drawing or a frame is sent to the page
at that point of it, so a map or a game in a `<canvas>` gets its click
where you made it. In a terminal that reports the mouse in pixels (kitty,
WezTerm, foot, Ghostty, xterm; see
[the mouse to the pixel](../intuituive/input.md#to-the-pixel)) it lands
on the exact pixel; elsewhere, on the middle of the cell.
Backspace takes back a letter, and Esc puts the hints away. A letter that
starts no label puts them away too, and says so. If the page is replaced
while hints are up (a reload, a script going to another page), the hints
end, since their labels were for the page that went, and the status line
says so; the rest of a label you were typing is swallowed rather than run
as other keys.

| Labels on the page | A control used from the projection |
|---|---|
| ![Hint labels on the links of a page](../../media/tapes/noctiluca/hints.png) | ![A select opened in a box from its hint](../../media/tapes/noctiluca-forms/control-box.png) |

## Find

Press `/`, type, and press Enter. Find looks in the text Noctiluca shows
in the current view, without regard to case. It highlights every match,
scrolls to the first, and the status line says "match 1 of 3". `n` goes
to the next match and `N` to the previous one, round and round. `/` opens
with your last search selected: Enter on it searches again, typing
replaces it, and an arrow key keeps it to edit. An empty search clears
it.

![Two matches of "bloom" highlighted, the first current](../../media/tapes/noctiluca-reading/find.png)

## History

`H` goes back and `L` goes forward. The arrows at the left of the address
line are dim when there is nowhere to go. `R` reloads the page.

## Bookmarks

`m` bookmarks this page: its address and title. `M` lists your bookmarks:
`↑` and `↓` (or `k` and `j`) move, Enter opens one, `d` removes it, Esc
closes the list.

Bookmarks live in `bookmarks.toml` in Noctiluca's data directory
(`~/.local/share/noctiluca` on Linux, or `$XDG_DATA_HOME/noctiluca`;
`~/Library/Application Support/noctiluca` on macOS; `%LOCALAPPDATA%\noctiluca`
on Windows). Each is a `[[bookmark]]` with a `url`, a `title` and, if you
add one by hand, a `keyword`:

```toml
[[bookmark]]
url = "https://docs.rs/serde"
title = "serde - Rust"
keyword = "sd"            # `sd` in the address bar opens it
```

A bookmark keyword works like a [shortcut](keys.md#keywords): with `{}`
in its address, the words after it fill it in.

## Tabs

`O` asks for an address and opens it in a new tab, after the one in
front. `g t` and `g T` go to the next and the previous tab, round the
ends; `g x` closes the tab in front (the last tab stays: `q` quits), and
`g u` opens the tab closed last again, up to 25 of them. `g l` lists the
tabs: Enter goes to one, `d` closes it.

With more than one tab open, the header's title gives way to the tabs,
each with its number and its name, the one in front bold. When they do
not all fit, the tab in front and the neighbours that fit are shown, with
the count of the tabs hidden at each end (`‹3`, `2›`). The status row
says `tab 2/5`.

**A tab in the background stays loaded.** Each tab is a page of its own
in Chrome: come back to it and its document, where it was scrolled and
the text typed in its fields are as you left them. Its page goes on
running in Chrome meanwhile, and what can be heard plays on: music, or a
video with its sound on. Chrome holds a video that makes no sound (one
with no sound track, or muted) while its tab is behind, and it picks up
where it stopped when the tab is in front again. None of a background
tab's frames are drawn.

In [the pixel view](media.md#the-pixel-view) the pixels on screen are the
tab in front's: on a switch they go, and the new tab's come with its
page's next frame. Theatre mode ends when its tab leaves the front, and a
field that had the keyboard gives it back.

A switch shows the tab at once, as it was last read, at the row you left
it on. Noctiluca then reads the page from Chrome again (a second or
more on a heavy page) and shows what changed while it was behind.
Back and forward are each tab's own. Only the tab in front is drawn and
read, so a background tab costs Chrome's memory and nothing of the
terminal's.

Eight pages are kept loaded. With more tabs than that, the page longest
in the background ends and its tab becomes its address: the tabs list
marks it `not loaded`, and going to it opens the address again (a form's
text in it is gone). A tab closed and opened again, and the tabs of a
restored session other than the one in front, start that way too.

## History and the session

Every page you open is a visit, kept in `history.tsv` in the data
directory (one line a visit: the time, the address, the title; the
newest 5,000, at most 8 MiB). `g h` opens the history with a search line: type words,
and the list keeps the pages that hold every word in their address or
title, newest first, each address once. Enter opens the row, `Ctrl+D`
forgets every visit to its address.

The tabs open are kept in `session.tsv` beside it. Start Noctiluca with
no address and they come back, the tab that was in front first; each of
the others loads when you go to it. Start it with an address and that
opens in a tab of its own, in front of them. A session is restored by
its addresses: a page's state from the last run is not kept.

Both can be turned off in [the config](config.md#startup):
`restore = false` starts with one tab every time, and `history = false`
keeps neither file.

## The F1 overlay

Press `F1` for every action, with the keys that run it. Type to narrow the
list, `↑` and `↓` to move, Enter to run one, Esc to close it.

![The F1 overlay: every action with its keys, and why some cannot run now](../../media/tapes/noctiluca/actions.png)

The list is live. An action that cannot run now shows why: "Nothing to go
back to.", "Find something first.", "No video or audio on this page.".
The media actions say what they would do now ("Pause the media"). A key
rebound in the config shows here at once, and this site's own keys come
first, marked with the site table they came from.
