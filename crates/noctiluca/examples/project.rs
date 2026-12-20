//! Print how a saved snapshot is laid out, as plain text, with no browser
//! and no terminal: `cargo run -p noctiluca --example project --
//! SNAPSHOT.json [COLUMNS] [projection|faithful|reader|plain]` (100 columns and
//! the projection by default; `ADAPT=-snap-grids` in the environment
//! switches rules as `--adapt` does). The snapshot is one `capture` saved, laid
//! out by Chrome at the same width. For work on the layout: a change is
//! read as a diff of this output, page by page.

use std::path::PathBuf;

use noctiluca::__private::adapt::Adapt;
use noctiluca::__private::layout::{Line, Marks, Piece, Span, project_source, projection, reader};
use noctiluca::__private::testing::snapshot_file;
use noctiluca::model::{Revisions, build, build_source};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: project SNAPSHOT.json [COLUMNS] [projection|faithful|reader|plain]");
        std::process::exit(2);
    };
    let columns: u16 = args.next().and_then(|c| c.parse().ok()).unwrap_or(100);
    let view = args.next().unwrap_or_else(|| "projection".into());
    let snapshot = snapshot_file(&PathBuf::from(path))?;
    let page = build(&snapshot, &mut Revisions::new());
    let mut marks = Marks::default();
    if view == "faithful" {
        marks.adapt = Adapt::none();
    } else if let Ok(list) = std::env::var("ADAPT") {
        // As `--adapt` takes it: `ADAPT=-snap-grids,-figure-flow`.
        marks.adapt = marks.adapt.apply(&list).map_err(std::io::Error::other)?;
    }
    let lines = if view == "reader" {
        reader(&page, columns, &marks)
            .into_iter()
            .flat_map(|piece| match piece {
                Piece::Text(lines) => lines,
                other => vec![Line {
                    spans: vec![Span::new(format!("<{other:?}>"), "")],
                }],
            })
            .collect()
    } else if view == "plain" {
        // Without the source's relationships (`layout::project`).
        projection(&page, columns, (8.0, 18.0), &marks)
    } else {
        // As the app lays a page out: with them.
        let source = build_source(&snapshot, &mut Revisions::new());
        project_source(&source, columns, (8.0, 18.0), &marks).lines
    };
    for line in lines {
        println!("{}", line.plain().trim_end());
    }
    Ok(())
}
