### Noctiluca: faults from a third look at real sites (0.1.2)

- **A diff's lines are on consecutive rows.** A code host's diff is a
  table whose rows are 24 px apart, a row and a third: rounded from
  Chrome's pixels, a blank row followed every third line (seen on a live
  commit page). A row of a table of code (most of the table's text is
  code) starts on the row under the row before it. Tables of prose keep
  their rows; a table row's cells stay on one row when its first cell is
  moved down to stay level with a box beside the table. Fixture
  `diff-rows.html` and a test.
