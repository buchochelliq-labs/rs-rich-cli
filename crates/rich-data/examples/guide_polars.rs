//! Guide: Polars DataFrames — run: cargo run -p rs-rich-data --features polars-lazy --example guide_polars [-- --svg docs/media/guide]
//!
//! The Polars snippets and pictures on `docs/guide/data/index.md` come from
//! this file.

use std::error::Error;
use std::path::PathBuf;

use rich::ColorSystem;

// --8<-- [start:imports]
use polars::prelude::{Column, DataFrame, IntoLazy, col, lit};
use rich::Console;
use rich_data::RowSource;
use rich_data::polars::{self as pl, LazySource};
// --8<-- [end:imports]

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// A service dashboard's numbers, typed by Polars: no inference needed.
fn services() -> Result<DataFrame> {
    Ok(DataFrame::new(vec![
        Column::new("service".into(), ["web", "api", "db", "billing"]),
        Column::new(
            "p99".into(),
            [Some(120.5f64), Some(35.0), None, Some(240.0)],
        ),
        Column::new("errors".into(), [3u32, 0, 0, 17]),
        Column::new("up".into(), [true, true, true, false]),
    ])?)
}

// --8<-- [start:frame]
fn frame(console: &Console) -> Result {
    let frame = services()?;
    // The schema in the format-neutral model, with Polars' type names.
    console.print(&pl::tree(frame.schema()));
    // Numbers stay numbers, so the table aligns them right; nulls are empty.
    let rows = pl::rows(&frame);
    console.print(&rows.to_table_data());
    Ok(())
}
// --8<-- [end:frame]

// --8<-- [start:lazy]
fn lazy(console: &Console) -> Result {
    let query = services()?.lazy().filter(col("errors").gt(lit(0u32)));
    // Collected two rows at a time: only one chunk is in memory.
    let mut source = LazySource::new(query, 2)?;
    while let Some(row) = source.next_row() {
        let row = row?;
        console.print_str(&format!("{} has {} errors", row[0].plain(), row[2].plain()));
    }
    Ok(())
}
// --8<-- [end:lazy]

fn main() {
    let shots = Shots::from_args("guide_polars");
    shots.shot("frame", 60, frame);
    shots.shot("lazy", 60, lazy);
}

/// `--svg DIR` writes each shot as `DIR/<topic>-<shot>.svg` from a pinned
/// console; without it, shots print to the terminal.
struct Shots {
    topic: &'static str,
    dir: Option<PathBuf>,
}

impl Shots {
    fn from_args(topic: &'static str) -> Self {
        let args: Vec<String> = std::env::args().collect();
        let dir = args
            .iter()
            .position(|a| a == "--svg")
            .map(|i| PathBuf::from(args.get(i + 1).expect("--svg takes a directory")));
        Shots { topic, dir }
    }

    fn shot(&self, name: &str, width: usize, f: impl FnOnce(&Console) -> Result) {
        let Some(dir) = &self.dir else {
            let console = Console::builder().theme(rich_ext::extended_theme()).build();
            return f(&console).expect("the shot renders");
        };
        let console = Console::builder()
            .width(width)
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .no_color(false)
            .theme(rich_ext::extended_theme())
            .build();
        let id = format!("{}-{name}", self.topic);
        let svg = console.export_svg(&id, &id, |console| {
            f(console).expect("the shot renders");
        });
        std::fs::create_dir_all(dir).expect("create the SVG directory");
        let path = dir.join(format!("{id}.svg"));
        std::fs::write(&path, svg).expect("write the SVG");
        eprintln!("wrote {}", path.display());
    }
}
