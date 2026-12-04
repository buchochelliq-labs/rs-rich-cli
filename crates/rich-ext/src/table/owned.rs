//! [`OwnedTableRows`]: rows of owned strings moved into a core [`Table`].
//!
//! Not part of upstream `rich`, and in rs-rich's `protocol` module until
//! 0.1.0 (#949); it needs nothing but `Table`'s public API.

use rich::Table;
use rich::table::Cell;

/// Transfer already-owned table rows without cloning every cell string.
///
/// This changes ownership only. Column definitions, measurement and
/// rendering follow the table's existing rules, including missing and extra
/// cells: each row is what [`Table::add_row`] would add, its strings moved
/// into [`Cell::Markup`] cells. Producers that parse into owned strings can
/// release their row collection as they populate a table instead of keeping
/// a second complete copy.
///
/// ```
/// use rich::Table;
/// use rich_ext::table::OwnedTableRows;
///
/// let mut table = Table::new();
/// table.add_column("Name");
/// table.extend_owned_rows(vec![vec!["Alice".to_string()], vec!["Bob".to_string()]]);
/// assert_eq!(table.row_count(), 2);
/// ```
///
/// This trait is sealed: only rs-rich-ext implements it (on core's types), so
/// methods can be added to it without a breaking change.
pub trait OwnedTableRows: crate::sealed::Sealed {
    /// Add each row of `rows`, moving its strings into the table.
    fn extend_owned_rows(&mut self, rows: Vec<Vec<String>>) -> &mut Self;
}

impl OwnedTableRows for Table {
    fn extend_owned_rows(&mut self, rows: Vec<Vec<String>>) -> &mut Self {
        for row in rows {
            self.add_row_cells(row.into_iter().map(Cell::Markup).collect());
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich::{Console, Justify};

    #[test]
    fn owned_rows_preserve_measurement_styles_and_missing_cells() {
        for width in [1, 12, 40, 80] {
            let console = Console::builder().width(width).force_terminal(true).build();
            let build = || {
                let mut table = Table::new()
                    .title("Rows")
                    .caption("owned or borrowed")
                    .show_lines(true);
                table.add_column("Name");
                table.add_column_justify("Value", Justify::Right);
                table
            };
            let mut borrowed = build();
            let mut owned = build();
            for row in [
                vec!["漢字\n🙂", "123"],
                vec!["short"],
                vec!["extra", "4", "ignored"],
            ] {
                borrowed.add_row(&row);
                owned.extend_owned_rows(vec![row.into_iter().map(str::to_owned).collect()]);
            }
            assert_eq!(
                console.render_to_string(&borrowed),
                console.render_to_string(&owned)
            );
        }
    }
}
