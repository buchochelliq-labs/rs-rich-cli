//! A stand-in for a web app that measures a connection
//! (`speed-standin.html`): a `<canvas>` gauge a script redraws, three
//! figures whose text changes about ten times a second, a GO button, a
//! `role=progressbar` and a `<meter>`. The model and the two drawings of
//! it (the projection's lines, the block view's text layer) on a snapshot
//! Chrome made of the page, with no browser; then the page itself in a
//! real browser, run by its button. The live tests run only when
//! `RICH_EMBED_CHROME` names a Chrome or Chromium binary, as
//! `tests/live.rs` does; without it each says it skipped and passes.
//! Nothing here, and no rule these tests cover, names a site.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use noctiluca::__private::engine::NodeId;
use noctiluca::__private::layout::{Line, Marks, project};
use noctiluca::__private::pixel_view::{TextRun, text_layer};
use noctiluca::__private::tab::{Command, Intent, Tab, Update};
use noctiluca::__private::testing::snapshot_file;
use noctiluca::__private::url::file_url;
use noctiluca::cdp::{ChromeBackend, ChromeOptions};
use noctiluca::model::{IndicatorKind, MediaKind, Page, Revisions, Role, build};
use rich_art::cells::ColorCell;
use rich_intuituive::interact::{Key, KeyCode};

/// The page's own ground colour, as the fixture's style has it.
const GROUND: [u8; 3] = [0xf4, 0xf1, 0xea];

fn snapshot() -> Page {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/speed-standin.json");
    build(&snapshot_file(&path).unwrap(), &mut Revisions::new())
}

fn projected(page: &Page, columns: u16) -> Vec<String> {
    project(page, columns, (8.0, 18.0), &Marks::default())
        .lines
        .iter()
        .map(Line::plain)
        .collect()
}

/// The block view's text over a frame of the page's ground with ink in
/// every cell, `cols` x `rows`: text is written where the frame shows
/// the browser painted some.
fn layer(page: &Page, cols: usize, rows: usize) -> Vec<TextRun> {
    let cells = vec![
        vec![
            ColorCell {
                glyph: '▘',
                fg: [0x1c, 0x24, 0x30],
                bg: GROUND,
            };
            cols
        ];
        rows
    ];
    text_layer(page, &cells, 0.0, cols, rows)
}

/// The text of each row of `runs` that has any, a run after the last.
fn rows_of(runs: &[TextRun], cols: usize) -> Vec<String> {
    let rows = runs.iter().map(|r| r.row).max().map_or(0, |r| r + 1);
    let mut out = vec![vec![' '; cols]; rows];
    for run in runs {
        for (at, c) in run.text.chars().enumerate() {
            if let Some(cell) = out[run.row].get_mut(run.column + at) {
                *cell = c;
            }
        }
    }
    out.into_iter()
        .map(|row| row.into_iter().collect::<String>().trim_end().to_string())
        .collect()
}

fn row_with<'a>(rows: &'a [String], text: &str) -> &'a str {
    rows.iter()
        .find(|r| r.contains(text))
        .unwrap_or_else(|| panic!("{text:?} not in {rows:#?}"))
}

#[test]
fn the_page_states_a_canvas_three_figures_a_button_a_progress_bar_and_a_meter() {
    let page = snapshot();
    let canvas: Vec<_> = page
        .media
        .iter()
        .filter(|m| m.kind == MediaKind::Canvas)
        .collect();
    assert_eq!(canvas.len(), 1, "the gauge");
    assert!(canvas[0].rect.width >= 300.0 && canvas[0].rect.height >= 200.0);
    let go = page
        .controls
        .iter()
        .find(|c| c.role == Role::Button)
        .expect("the button");
    assert_eq!(go.name, "GO");
    let progress = page
        .indicators
        .iter()
        .find(|i| i.kind == IndicatorKind::Progress)
        .expect("the progress bar");
    assert_eq!(
        (
            progress.label.as_str(),
            progress.value,
            progress.min,
            progress.max
        ),
        ("Run progress", Some(0.0), 0.0, 100.0)
    );
    assert!(progress.media.is_none(), "a plain box, not a drawing");
    assert!(
        progress.label_in_text,
        "the line over it, Progress, says its name already"
    );
    let meter = page
        .indicators
        .iter()
        .find(|i| i.kind == IndicatorKind::Meter)
        .expect("the meter");
    assert_eq!(
        (meter.label.as_str(), meter.value, meter.min, meter.max),
        ("Line quality", Some(0.0), 0.0, 10.0)
    );
    assert_eq!(meter.bands, Some((4.0, 7.0, 9.0)));
    let text: String = page
        .blocks
        .iter()
        .map(|b| noctiluca::model::plain(&b.runs))
        .collect::<Vec<_>>()
        .join("\n");
    for word in ["Ping", "Download", "Upload", "Mbps", "Ready"] {
        assert!(text.contains(word), "{word:?} in {text:?}");
    }
}

#[test]
fn the_projection_draws_the_bar_and_the_meter_as_native_bars() {
    let lines = projected(&snapshot(), 100);
    // The bar under its own line of text, Progress, without its name a
    // second time.
    let heading = lines.iter().position(|l| l.trim() == "Progress").unwrap();
    let bar = lines[heading..]
        .iter()
        .find(|l| l.contains('━'))
        .expect("the bar");
    assert!(
        bar.trim_start().starts_with('━') && bar.ends_with(" 0%"),
        "{bar:?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains("Run progress")),
        "{lines:#?}"
    );
    // The meter's label starts where the page's text does, not where the
    // label it replaced ended.
    let meter = row_with(&lines, "Line quality");
    assert!(
        meter.trim_start().starts_with("Line quality ━"),
        "{meter:?}"
    );
    assert!(
        meter.ends_with(" 0 of 10"),
        "its value and its range: {meter:?}"
    );
    assert_eq!(meter.find("Line quality"), lines[heading].find("Progress"));
    assert!(lines.iter().any(|l| l.contains("GO")), "{lines:#?}");
    // A figure set two rows tall is one row of text, and its unit is
    // right under it; the row saved is under the unit.
    let figures = lines
        .iter()
        .position(|l| l.contains("0.0"))
        .expect("the figures");
    assert!(lines[figures - 1].contains("Ping"), "{lines:#?}");
    assert!(lines[figures + 1].contains("Mbps"), "{lines:#?}");
    assert!(lines[figures + 2].trim().is_empty(), "{lines:#?}");
}

#[test]
fn the_block_view_draws_the_bar_and_the_meter_with_their_value_and_range() {
    let mut page = snapshot();
    let rows = rows_of(&layer(&page, 100, 37), 100);
    // Each on one row: its label where the line starts, its bar, then
    // what it reads.
    let bar = rows
        .iter()
        .find(|r| r.trim_start().starts_with('━'))
        .expect("the bar");
    assert!(bar.ends_with(" 0%"), "{bar:?}");
    assert!(
        !rows.iter().any(|r| r.contains("Run progress")),
        "{rows:#?}"
    );
    let meter = row_with(&rows, "Line quality");
    assert!(
        meter.trim_start().starts_with("Line quality ━"),
        "{meter:?}"
    );
    assert!(
        meter.ends_with(" 0 of 10"),
        "its value and its range: {meter:?}"
    );
    assert_eq!(
        bar.find('━'),
        meter.find("Line quality"),
        "both start where the page's text does"
    );
    // A figure and its unit on two rows, with nothing between.
    let figures = rows.iter().position(|r| r.contains("0.0")).unwrap();
    assert!(rows[figures + 1].contains("Mbps"), "{rows:#?}");
    // The figures and the button are text too.
    for word in ["Ping", "Download", "Upload", "GO", "Ready"] {
        assert!(
            rows.iter().any(|r| r.contains(word)),
            "{word:?} in {rows:#?}"
        );
    }
    // Where the frame is one flat colour the browser painted no text
    // (it is hidden, or under something): none is written there. The
    // bars are the page's state, and stay.
    let flat = vec![
        vec![
            ColorCell {
                glyph: ' ',
                fg: GROUND,
                bg: GROUND,
            };
            100
        ];
        37
    ];
    let unseen = rows_of(&text_layer(&page, &flat, 0.0, 100, 37), 100);
    assert!(!unseen.iter().any(|r| r.contains("Ping")), "{unseen:#?}");
    assert!(unseen.iter().any(|r| r.contains("0 of 10")), "{unseen:#?}");
    // As the page moves them, so do the bars: eight of ten cells lit, in
    // the colour of a meter in its best band.
    for indicator in &mut page.indicators {
        match indicator.kind {
            IndicatorKind::Meter => indicator.value = Some(8.0),
            _ => indicator.value = Some(50.0),
        }
    }
    let runs = layer(&page, 100, 37);
    let rows = rows_of(&runs, 100);
    assert!(row_with(&rows, "Line quality").ends_with(" 8 of 10"));
    assert!(
        rows.iter()
            .any(|r| r.trim_start().starts_with('━') && r.ends_with(" 50%"))
    );
    let meter_row = runs
        .iter()
        .find(|r| r.text == "Line quality")
        .expect("the label")
        .row;
    let lit: Vec<&TextRun> = runs
        .iter()
        .filter(|r| r.row == meter_row && r.text.starts_with('━'))
        .collect();
    assert_eq!(lit.len(), 2, "the lit part and the track: {lit:#?}");
    let cells = |r: &TextRun| r.text.chars().count();
    assert_eq!(
        cells(lit[0]) * 10,
        (cells(lit[0]) + cells(lit[1])) * 8,
        "eight tenths lit"
    );
    assert_eq!(lit[0].ink, Some("green"), "the terminal's green");
    assert_eq!(lit[1].ink, None);
}

#[test]
fn a_range_that_is_no_share_is_read_as_its_value_and_its_ends() {
    let page = snapshot();
    let mut meter = page
        .indicators
        .iter()
        .find(|i| i.kind == IndicatorKind::Meter)
        .unwrap()
        .clone();
    meter.value = Some(8.0);
    assert_eq!(meter.readout(), "8 of 10");
    meter.min = 2.0;
    assert_eq!(meter.readout(), "8 (2 to 10)");
    // A range of 0 to 100 or 0 to 1 is a share; the page's own words win.
    (meter.min, meter.max, meter.value) = (0.0, 100.0, Some(72.0));
    assert_eq!(meter.readout(), "72%");
    meter.text = Some("72 points".into());
    assert_eq!(meter.readout(), "72 points");
}

fn chrome() -> Option<PathBuf> {
    let binary = std::env::var_os("RICH_EMBED_CHROME");
    if binary.is_none() {
        eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
    }
    binary.map(PathBuf::from)
}

fn fixture() -> String {
    file_url(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/speed-standin.html"))
        .unwrap()
}

/// A tab on a real browser, and what it sent so far.
struct Live {
    tab: Tab,
    updates: Receiver<Update>,
    page: Option<Arc<Page>>,
    /// How many frames each region sent.
    frames: Vec<NodeId>,
    /// Each text the download figure had, as the pages came.
    download: BTreeSet<String>,
}

impl Live {
    fn open(binary: PathBuf) -> Live {
        let backend = ChromeBackend::start(ChromeOptions::new(120, 40).binary(binary)).unwrap();
        let (send, updates) = mpsc::channel();
        let tab = Tab::spawn(Box::new(backend), move |u| {
            let _ = send.send(u);
        });
        let mut live = Live {
            tab,
            updates,
            page: None,
            frames: Vec::new(),
            download: BTreeSet::new(),
        };
        let url = fixture();
        live.tab.send(Command::Open(url.clone()));
        live.wait("the page", |p| {
            p.url == url && p.controls.iter().any(|c| c.role == Role::Button)
        });
        live
    }

    fn pump(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            match self.updates.recv_timeout(Duration::from_millis(20)) {
                Ok(Update::Page(page)) => {
                    if let Some(figure) = figure(&page, "Download") {
                        self.download.insert(figure);
                    }
                    self.page = Some(page);
                }
                Ok(Update::Frame(frame)) => self.frames.push(frame.node),
                _ => {}
            }
        }
    }

    /// Wait up to 30 s for a page that `ok` accepts.
    fn wait(&mut self, what: &str, ok: impl Fn(&Page) -> bool) -> Arc<Page> {
        let start = Instant::now();
        loop {
            if let Some(page) = self.page.as_ref().filter(|p| ok(p)) {
                return page.clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "timed out waiting for {what}"
            );
            self.pump(Duration::from_millis(50));
        }
    }

    /// Watch the gauge: its frames come while it moves.
    fn watch_the_gauge(&mut self) -> NodeId {
        let page = self.page.clone().unwrap();
        let gauge = page
            .media
            .iter()
            .find(|m| m.kind == MediaKind::Canvas)
            .expect("the gauge")
            .node;
        self.tab.send(Command::Regions {
            on_screen: vec![gauge],
            intervals: Vec::new(),
            scale: 1.0,
        });
        gauge
    }

    /// The run, from the first figure that moved to its end: the figures
    /// changed on the way, the bar moved, the gauge sent frames, and the
    /// meter reads the line's quality.
    fn follow_the_run(&mut self, gauge: NodeId) {
        let moving = self.wait("the run under way", |p| {
            p.indicators
                .iter()
                .any(|i| i.kind == IndicatorKind::Progress && i.value.is_some_and(|v| v > 0.0))
        });
        assert_ne!(figure(&moving, "Ping").as_deref(), Some("0"), "ping read");
        let done = self.wait("the end of the run", |p| {
            p.blocks
                .iter()
                .any(|b| noctiluca::model::plain(&b.runs).trim() == "Done")
        });
        assert_eq!(figure(&done, "Download").as_deref(), Some("287.4"));
        assert_eq!(figure(&done, "Upload").as_deref(), Some("95.8"));
        assert!(
            self.download.len() >= 4,
            "the figure changed as it ran: {:?}",
            self.download
        );
        let frames = self.frames.iter().filter(|n| **n == gauge).count();
        assert!(frames >= 2, "the gauge sent {frames} frames while it moved");
        let progress = done
            .indicators
            .iter()
            .find(|i| i.kind == IndicatorKind::Progress)
            .unwrap();
        assert_eq!(progress.value, Some(100.0));
        let meter = done
            .indicators
            .iter()
            .find(|i| i.kind == IndicatorKind::Meter)
            .unwrap();
        assert_eq!((meter.value, meter.max), (Some(8.0), 10.0));
        // The meter draws: a bar in the projection, and in the block view
        // with its value and its range.
        let lines = projected(&done, 120);
        let line = row_with(&lines, "Line quality");
        assert!(line.contains('━') && line.ends_with(" 8 of 10"), "{line:?}");
        let rows = rows_of(&layer(&done, 120, 37), 120);
        let row = row_with(&rows, "Line quality");
        assert!(row.contains('━') && row.ends_with(" 8 of 10"), "{row:?}");
        assert!(
            rows.iter()
                .any(|r| r.trim_start().starts_with('━') && r.ends_with(" 100%")),
            "{rows:#?}"
        );
        // The button offers another run.
        assert!(
            done.controls
                .iter()
                .any(|c| c.role == Role::Button && c.name == "AGAIN"),
            "the button after the run"
        );
    }
}

/// The figure under the word `name`: the word after it in the page's
/// text, in the page's order.
fn figure(page: &Page, name: &str) -> Option<String> {
    let text: Vec<String> = page
        .blocks
        .iter()
        .map(|block| noctiluca::model::plain(&block.runs))
        .collect();
    let text = text.join(" ");
    let mut words = text.split_whitespace();
    words.find(|word| *word == name)?;
    words.next().map(str::to_string)
}

#[test]
fn a_click_on_the_button_starts_the_run_and_the_page_moves() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::open(binary);
    let gauge = live.watch_the_gauge();
    let page = live.page.clone().unwrap();
    assert_eq!(figure(&page, "Download").as_deref(), Some("0.0"));
    // A hint and a click both come to this: a click on the control.
    let go = page
        .controls
        .iter()
        .find(|c| c.role == Role::Button)
        .unwrap();
    live.tab.send(Command::Act {
        binding: go.binding(&page),
        intent: Intent::Click,
    });
    live.follow_the_run(gauge);
}

#[test]
fn enter_on_the_focused_button_starts_the_run() {
    let Some(binary) = chrome() else { return };
    let mut live = Live::open(binary);
    let gauge = live.watch_the_gauge();
    let page = live.page.clone().unwrap();
    let go = page
        .controls
        .iter()
        .find(|c| c.role == Role::Button)
        .unwrap();
    live.tab.send(Command::Act {
        binding: go.binding(&page),
        intent: Intent::Focus,
    });
    live.pump(Duration::from_millis(300));
    live.tab.send(Command::Key(Key::new(KeyCode::Enter)));
    live.follow_the_run(gauge);
}
