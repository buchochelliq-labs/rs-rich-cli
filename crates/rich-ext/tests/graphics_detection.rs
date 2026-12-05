//! The graphics detection table (`fixtures/graphics_detection.tsv`), which
//! rs-rich-art's fallback detection is checked against too: what
//! [`Capabilities::detect`] reports for each environment, through
//! [`Report::to_target_capabilities`](rich_ext::capabilities::Report::to_target_capabilities).

use rich_ext::capabilities::{Capabilities, MapEnvironment};
use rich_ext::environment::Support;

const TABLE: &str = include_str!("fixtures/graphics_detection.tsv");

fn support(word: &str) -> Support {
    match word {
        "no" => Support::Unsupported,
        "inferred" => Support::Inferred,
        "confirmed" => Support::Confirmed,
        other => panic!("unknown support {other:?}"),
    }
}

#[test]
fn the_detector_follows_the_shared_table() {
    let mut rows = 0;
    for line in TABLE
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let columns: Vec<&str> = line.split('\t').collect();
        let [tty, vars, sixel, kitty, iterm] = columns[..] else {
            panic!("bad row {line:?}");
        };
        let mut env = if tty == "yes" {
            MapEnvironment::tty()
        } else {
            MapEnvironment::new()
        };
        for pair in vars.split(' ').filter(|p| *p != "-") {
            let (name, value) = pair.split_once('=').expect("NAME=value");
            env = env.var(name, value);
        }
        let caps = Capabilities::detect(&env).to_target_capabilities();
        assert_eq!(
            (caps.sixel, caps.kitty, caps.iterm),
            (support(sixel), support(kitty), support(iterm)),
            "{line}"
        );
        rows += 1;
    }
    assert!(rows > 30, "the table has {rows} rows");
}

#[test]
fn the_cell_size_reaches_the_target() {
    let env = MapEnvironment::tty().var("RICH_CELL_PIXELS", "9x18");
    let caps = Capabilities::detect(&env).to_target_capabilities();
    assert_eq!(
        caps.cell_pixels,
        Some(rich_ext::environment::CellPixels::new(9, 18))
    );
    let window = MapEnvironment::tty().cell_pixels(10, 20);
    let caps = Capabilities::detect(&window).to_target_capabilities();
    assert_eq!(
        caps.cell_pixels,
        Some(rich_ext::environment::CellPixels::new(10, 20))
    );
    let pipe = MapEnvironment::new().cell_pixels(10, 20);
    assert_eq!(
        Capabilities::detect(&pipe)
            .to_target_capabilities()
            .cell_pixels,
        None
    );
}
