//! Print how a saved snapshot is laid out, as plain text, with no browser
//! and no terminal: `cargo run -p noctiluca --example project --
//! SNAPSHOT.json [COLUMNS] [projection|faithful|reader|plain|blocks]` (100 columns and
//! the projection by default; `ADAPT=-snap-grids` in the environment
//! switches rules as `--adapt` does; `STYLES=1` prints each span with its
//! style, `[text|style]`; `STRIPS=1` the pinned and docked strips too). The snapshot is one `capture` saved, laid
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
        eprintln!(
            "usage: project SNAPSHOT.json [COLUMNS] [projection|faithful|reader|plain|blocks]"
        );
        std::process::exit(2);
    };
    let columns: u16 = args.next().and_then(|c| c.parse().ok()).unwrap_or(100);
    let view = args.next().unwrap_or_else(|| "projection".into());
    let snapshot = snapshot_file(&PathBuf::from(path))?;
    let page = build(&snapshot, &mut Revisions::new());
    if view == "blocks" {
        // The model's blocks, one a line: kind, box, text.
        for block in &page.blocks {
            let text: String = block
                .runs
                .iter()
                .map(|r| match &r.picture {
                    Some(p) => format!("<img {}x{} {:?}>", p.width, p.height, p.alt),
                    None => r.text.clone(),
                })
                .collect();
            let r = block.rect;
            println!(
                "{:?} [{:.0},{:.0} {:.0}x{:.0}] layer={:?} covered={} {:?}",
                block.kind,
                r.x,
                r.y,
                r.width,
                r.height,
                block.stack.layer,
                block.stack.covered,
                text.chars().take(100).collect::<String>()
            );
        }
        for (i, m) in page.media.iter().enumerate() {
            let r = m.rect;
            println!(
                "media {i}: {:?} [{:.0},{:.0} {:.0}x{:.0}] {:?} {:?}",
                m.kind,
                r.x,
                r.y,
                r.width,
                r.height,
                m.alt,
                m.src.chars().take(60).collect::<String>()
            );
        }
        for shelf in &page.shelves {
            println!("shelf {shelf:?}");
        }
        for float in &page.floats {
            println!("float {float:?}");
        }
        for layer in &page.layers {
            println!("layer {layer:?}");
        }
        println!("grounds {:?}", page.grounds);
        println!("article {:?} of {} blocks", page.article, page.blocks.len());
        return Ok(());
    }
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
        // (`STRIPS=1` prints the pinned and docked strips after it.)
        let source = build_source(&snapshot, &mut Revisions::new());
        let projected = project_source(&source, columns, (8.0, 18.0), &marks);
        let mut lines = projected.lines;
        if std::env::var("STRIPS").is_ok() {
            for (name, strip) in [("pinned", &projected.pinned), ("docked", &projected.docked)] {
                if let Some(strip) = strip {
                    lines.push(Line {
                        spans: vec![Span::new(format!("-- {name} --"), "")],
                    });
                    lines.extend(strip.lines.iter().cloned());
                }
            }
        }
        lines
    };
    for line in lines {
        if std::env::var("STYLES").is_ok() {
            println!(
                "{}",
                line.spans
                    .iter()
                    .map(|s| format!("[{}|{}]", s.text, s.style))
                    .collect::<String>()
            );
        } else {
            println!("{}", line.plain().trim_end());
        }
    }
    Ok(())
}
