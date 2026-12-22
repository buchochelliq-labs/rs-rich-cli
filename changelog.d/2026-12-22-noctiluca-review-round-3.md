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
