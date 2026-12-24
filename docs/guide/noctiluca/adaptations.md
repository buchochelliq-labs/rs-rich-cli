# Live logs and adaptations

## Live logs

A chat beside a stream, a build log, a feed of events: any box the page
marks `role=log` or `aria-live`, or any scroll box the page keeps
appending rows to, is a **live log**. Noctiluca knows it from those
constructs alone, never from the site. New rows arrive within a fraction
of a second, and only they are read: the rest of the page is not read
again.

- The log shows its **newest entries**, in its own box, and follows them.
- `{` scrolls it up. It then holds still while new entries come. `}`
  scrolls it down, and at its end it follows again.
- Each entry keeps its colours (an author's name) and its small pictures
  (badges, emotes).
- A chat's input is an ordinary field: `f` and its hint, type, Enter, then
  its Send button.

![A chat log beside a playing stream in Noctiluca's projection, its badges and emotes drawn in their lines](../../media/tapes/stream-with-log/stream.png)

## Terminal adaptations

A page is drawn as Chrome lays it out, with a few named rules that make
it read better in cells. Each rule is about constructs, never about a
site, and each can be switched off.

| Rule | What it does | Default |
|---|---|---|
| `decorative-images` | Drops spacers, tracking pixels, and icon-sized pictures marked decorative (`alt=""`, `aria-hidden`) | on |
| `inline-pictures` | Keeps small pictures (emotes, badges) in their line | on |
| `badge-text` | Where pictures are not drawn in a graphics protocol (`--images none`, or half blocks), a picture of three cells or fewer in front of a line's text, whose alt text needs more room (a chat badge before the author's name), reads as its alt text, dimmed, when that is short (14 cells, a trailing "badge" left out): `moderator ada`; a badge with a long name says nothing. A small drawing standing alone (an SVG icon of at most 32 px a side: a rail's house, a tick after a name) with a name of at most 14 cells, its own or that of the link or label that wraps it alone, reads as that name too: in a bar what follows moves along; in the page it keeps the icon's box and runs on over the free cells after it, cut with `…` before the next box. In Kitty, Sixel or iTerm2 graphics, a badge or an icon is drawn as its picture. Off, it is drawn as its picture (or its cells), as emotes among the words are | on |
| `cap-pictures` | Caps a picture's height; what is under it moves up | on |
| `captions` | Picture descriptions (`D`): an `Image: …` line under a picture with alt text and no caption, and the alt text under a drawn picture in reader mode. Off, the alt text stands in the picture's box, wrapped, until the picture is drawn over it, and where no picture is drawn | off: no browser shows alt text beside a picture that loaded |
| `icon-buttons` | Shows every button, icon-only ones too, as `[ label ]` from its name; an icon-only one with a known icon's name as its glyph, `[⋯]`, `[✕]`, `[🔍]` | on |
| `snap-grids` | Alike cards that Chrome gave fewer than 24 cells each flow into fewer columns of at least 32. A grid Chrome fitted stays as Chrome arranged it, and so does one whose items differ in width (a lead story's headline, picture and side column), unless a column that holds more than a label is under 24 cells | on |
| `whole-words` | A word is never broken over rows while the screen has the cells for it: a box narrower than its longest word takes the cells from what is at its right (a text starts later, a picture gives a few cells, an icon moves along). A one-word label that still cannot fit is shortened with `…`. Off, a long word is cut at its box's edge (`Subscriptio` over `ns`) | on |
| `floats` | Text runs beside a floated box (an encyclopedia's infobox, a thumbnail in an article) by the terminal's rows: the float is placed whole, a paragraph that starts while its rows last is wrapped to the columns beside it (24 at least), and what it has left goes on at the whole width under it. Off, each box keeps Chrome's columns | on |
| `figure-flow` | Keeps genuine source figures and captions together, stacking them and surrounding ordinary prose by measured terminal height. Uses source relationships; faithful mode and popup underlays keep source placement | on |
| `collapse-nav` | On a narrow terminal (under 100 columns), a navigation or sidebar becomes one row of its links | on |
| `collapse-gaps` | Rows blank across the whole page (an empty ad slot, a hidden menu, a spacer) collapse to one blank row; and blocks pack upwards: under the box above it a box starts on the next row, one blank row on when the page set it apart (a paragraph's margin), two when it starts a band of its own, never more, while boxes the page started at one height side by side (a row of cards, a headline and the picture beside it) start level | on |
| `text-over-pictures` | Draws a picture of text (a heading or button image, a banner) as its text | off: it changes meaning |
| `live-tail` | A live log shows its newest entries unless you scrolled it up | on |
| `page-colors` | Keeps the page's saturated text colours (a red label, a chat name), readable on your terminal; greys follow your terminal's own colour. A bar or a button the page paints in a saturated colour (a box six rows tall at most: Hacker News's orange bar, a Subscribe button) keeps that ground, with black or white text on it, whichever reads. Off, the page's own colours: on a light terminal as the page wrote them, on white; on a dark one with their lightness turned over (dark text reads light, a red stays red), on black | on |
| `screen-reader-twins` | A price shown in parts for looks (`$`, `29`, a raised `99`, hidden from screen readers) beside the whole price in visually hidden text reads as the whole one, `$29.99`, not `$2999`. Only when the two say the same digits, so hidden hints stay hidden | on |
| `indicators` | A meter, progress bar or rating the page states on a `<canvas>` or `<svg>` is drawn as a native bar, dial or stars in its place; off, its picture is drawn | on |
| `shelves` | A [shelf](reading.md#shelves) (a box that scrolls sideways over alike items: "Customers also viewed", a row of videos) gets a strip under it, `‹ 1–3 of 6 ›`, and `<` and `>` page it; the shelf's own arrow buttons (a few cells wide, at its ends) give way to the strip. Off, the items in its box show with no strip | on |
| `one-row-bars` | A top or bottom bar Chrome draws one line tall (a cookie banner, a toolbar) stays one row: its text takes the cells it needs, pushing what follows right, and is cut with `…` at the edge; a non-modal banner's buttons go beside its text, `We use cookies to run the shop. [ Accept ] [ Decline ]` | on |
| `fold-labels` | A short label alone on its row (two words, 16 cells at most: `Sponsored`, `New`) right above a title (a heading or a link) at its left edge goes in front of it: `Sponsored · Tidewell 1.7 L Electric Kettle` | on |
| `bandwidth` | Lowers a video's frame rate and picture tier when the terminal is short of bandwidth | on |

- `a` (`Alt+A` in the plain keys) toggles between the adapted and the
  **faithful** projection, with no rule at all.
- `?` (`Alt+I`), or going to `about:noctiluca`, opens the about page:
  the version, the browser, the rules and which are on, and the codecs
  the browser says it plays.
- `--adapt=-decorative-images,-collapse-nav` switches rules off for one
  run, and `--adapt=+text-over-pictures` switches one on. `--no-adapt`
  switches every rule off.
- In the config, `[adapt]` sets each rule by its name:

  ```toml
  [adapt]
  collapse-nav = false
  text-over-pictures = true
  ```

Source-aware grids use actual DOM item ownership, including nested allocation.
Explicit `display: contents` wrappers preserve semantic ancestry while their
formatting children participate in the grid. Unequal spans retain their source
columns when they fit; at narrow widths, complete source items stack as measured
units. Missing formatting facts and uncertain or positioned containers keep their
source arrangement. Figure flow is rectangular composition; it does not implement CSS floats or per-line
text exclusions. Image links retain their actual source action through decode;
caption and foreground links keep their own targets.
