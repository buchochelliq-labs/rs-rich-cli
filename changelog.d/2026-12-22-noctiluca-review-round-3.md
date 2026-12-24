### Noctiluca: faults from a third look at real sites (0.1.2)

- **A diff's lines are on consecutive rows.** A code host's diff is a
  table whose rows are 24 px apart, a row and a third: rounded from
  Chrome's pixels, a blank row followed every third line (seen on a live
  commit page). A row of a table of code (most of the table's text is
  code) starts on the row under the row before it. Tables of prose keep
  their rows; a table row's cells stay on one row when its first cell is
  moved down to stay level with a box beside the table. Fixture
  `diff-rows.html` and a test.
- **A diff's lines keep their indent.** A code cell's text keeps its
  spaces (`white-space: pre-wrap`), but a table cell's runs were
  collapsed like a paragraph's: every line of a diff started at the left
  edge. Text that keeps its spaces holds its indent (and, in code, runs
  of two or more spaces) as no-break spaces; a table cell with such text
  is a line of code, its first text as far from the cell's edge as Chrome
  put it, so a line whose `+` or `-` is set in the cell's padding (a box
  of its own, or generated content) and a line with none stay level.
  Checked on both of a code host's diff layouts. Fixtures `diff-rows.html`
  and `diff-table.html` and a test.
- **A wrapped line of code hangs under its text.** A diff's line too
  long for its row continued at the cell's left edge, with no sign and
  no indent: it read as a new line. A line that keeps its indent (held
  spaces, and a diff's `+` or `-` after them) continues under its own
  first word, by at most half the row's width. Any wrapped text with a
  held indent, not only a diff's. Fixture `diff-rows.html` and a test.
- **A consent box in a corner leaves the page its adaptations.** Under
  any dialog that was not a bar across the view, the page was laid out
  with every adaptation off, at Chrome's pixels: a question-and-answer
  page with a cookie box in its bottom left corner had six blank rows
  between a question's first paragraph and its code, for as long as the
  box was up. A non-modal box fixed at the view's bottom that takes at
  most a quarter of the view floats over the page as a bar does; modal
  dialogs and popups elsewhere are unchanged. Fixture `corner-box.html`
  and a test.
- **A small icon reads as its name in cells.** An icon of two or three
  cells was a smear of its ink: a video site's guide rail was four
  partial blocks, a code host's logo two. Where pictures are drawn in
  cells, a small drawing standing alone (an SVG, or an image whose
  source is one, at most 32 px a side) with a name of at most 14 cells
  reads as that name: its own, or the `aria-label` or `title` of the
  link or label that wraps it alone (up to six ancestors, none showing
  words of its own; a label the page keeps but does not lay out is not
  beside the icon). In a bar what follows moves along; in the page the
  name keeps the icon's own box, so nothing around it moves, and runs on
  over the free cells after it, cut with `…` a cell before the next box
  (`Subscri…` in a rail six cells wide). Avatars and other photos keep
  their cells, as do names that are sentences. In Kitty, Sixel and
  iTerm2 graphics the icon is drawn. Part of the `badge-text`
  adaptation: `--adapt=-badge-text` draws the cells. Fixtures
  `guide-rail.html` and `small-icons.html` and a test.
- **An evenly spaced list's items are on consecutive rows.** A reference
  page's contents list sets its links 12 px apart, 28 or 32 px from one
  to the next: more than the half row the 24 px rule covers, less than a
  blank row, so the rows rounded to a blank row at some gaps and none at
  others. A list item under the item before it, at its left edge, as
  tall a line, and as far from it as its neighbour is from its own,
  starts on the next row. A card built as a list item, its lines of
  several sizes set unevenly apart, keeps its rows (a marketplace's
  cards, checked). Fixture `contents-list.html` and a test.
- **A count's icon reads as its word.** A row of counts, each a link
  round an unnamed drawing and a number, read `277 • 768 • 2 • 0`: the
  icons were dropped as decoration beside the link's words, and the
  numbers said nothing. Where the link (or a box up to six ancestors up)
  shows a short text and is named for more than it shows, by its
  `aria-label`, the text its `aria-labelledby` points at (a tooltip not
  laid out) or its `title`, and the name starts with the shown text, the
  icon reads as the one or two words after it: `forks 277 • stars 768 •
  issues 2 • pull requests 0` on a code host's repository list, `|
  comments 173` on a news site's bylines. Fixture `count-icons.html` and
  a test.
- **A row too long for its card wraps under the card's edge.** A line
  of boxes longer in cells than in Chrome's pixels (a card's row of
  counts, each icon now a word) moved left to fit on one row, into any
  cells free on that row: out of its card, into the gutter before the
  sidebar. It no longer moves left of the box it is under, the text
  that ends right above it and starts at most three cells left of it;
  what does not fit goes onto the next row from that edge. A bar at the
  top of a page, with nothing above it, still moves left. Fixture
  `count-row-card.html` and a test.
- **An icon's name is its link's face.** The name an icon reads as
  carries the control of the link (or label) the icon is in, in a bar
  and in the page: a click on it and its hint are the link's, as the
  icon's cells were (an image link's name was painted with no control,
  and could not be clicked). A character with no width in the name (an
  accent written apart from its letter, a variation selector, a joiner)
  stays with the one before it; the painting stopped at it. Fixture
  `icon-names.html` and a test.
