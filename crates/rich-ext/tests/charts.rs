//! Charts (0.0.15 workstream 1): sparklines, bars, histograms, and line and
//! scatter plots, in every glyph set, with colour on and off. The width
//! sweep and the ASCII checks also cover the KPI and status renderables of
//! workstream 2, whose snapshots are in `kpi.rs`.

use std::sync::Arc;

use rich::cells::cell_len;
use rich::{Cell, ColorSystem, Console, Live, Panel, Renderable, Table};
use rich_ext::chart::{
    Axis, Band, Bar, BarChart, BarGroup, BulletChart, Canvas, Charset, Chart, Dataset, Direction,
    FillGauge, Gauge, GraphType, Heatmap, Histogram, KpiCard, Labels, Levels, LineChart, LineGauge,
    LineSet, MapResolution, Marker, Orientation, Series, SeriesKind, Sparkline, State, Status,
    StatusMatrix, Timeline, ValueFormat,
};

fn plain(width: usize) -> Console {
    Console::builder().width(width).color_system(None).build()
}

fn ascii(width: usize) -> Console {
    Console::builder()
        .width(width)
        .color_system(None)
        .ascii_only(true)
        .build()
}

fn color(width: usize) -> Console {
    Console::builder()
        .width(width)
        .force_terminal(true)
        .color_system(Some(ColorSystem::Standard))
        // Explicit, so an inherited NO_COLOR cannot turn colour off here.
        .no_color(false)
        .theme(rich_ext::extended_theme())
        .build()
}

fn no_color(width: usize) -> Console {
    Console::builder()
        .width(width)
        .force_terminal(true)
        .color_system(Some(ColorSystem::Standard))
        .no_color(true)
        .theme(rich_ext::extended_theme())
        .build()
}

/// What `print` writes: the segments and the newline that ends the last
/// line, so a renderable that ends its own last line shows as a blank one.
fn render(console: &Console, r: &dyn Renderable) -> String {
    let segments = r.rich_render(console, &console.options());
    let mut out = console.segments_to_string(&segments);
    if !segments.is_empty() {
        out.push('\n');
    }
    out
}

/// `s` without CSI escape sequences.
fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

const VALUES: [f64; 12] = [
    3.0, 5.0, 4.0, 8.0, 12.0, 9.0, 7.0, 11.0, 15.0, 13.0, 10.0, 6.0,
];

fn line_chart() -> LineChart {
    LineChart::new()
        .series(Series::from_values(
            "rx",
            [1.0, 4.0, 2.0, 6.0, 5.0, 8.0, 7.0],
        ))
        .series(Series::from_values(
            "tx",
            [6.0, 5.0, 5.0, 3.0, 2.0, 2.0, 1.0],
        ))
        .height(5)
}

// ------------------------------------------------------------- sparklines

#[test]
fn sparkline_snapshots() {
    let s = Sparkline::new(VALUES);
    assert_eq!(render(&plain(40), &s), "▁▂▂▄▆▅▃▆█▇▅▃\n");
    assert_eq!(
        render(&plain(40), &s.clone().charset(Charset::Braille)),
        "⣠⣠⣶⣴⣿⣦\n"
    );
    assert_eq!(
        render(&plain(40), &s.clone().charset(Charset::Ascii)),
        "_..:+=-+#*=-\n"
    );
    // An ASCII console gets ASCII whatever was asked for.
    assert_eq!(
        render(&ascii(40), &s.clone().charset(Charset::Braille)),
        "_..:+=-+#*=-\n"
    );
    assert_eq!(
        render(&plain(40), &s.clone().min_max(true).threshold(12.0)),
        "▁▂▂▄▆▅▃▆█▇▅▃ min 3 max 15 2 > 12\n"
    );
}

#[test]
fn sparkline_colour_on_and_off() {
    let s = Sparkline::new([1.0, 5.0, 3.0]).min_max(true);
    assert_eq!(
        render(&color(40), &s),
        "\x1b[34m▁\x1b[0m\x1b[1;32m█\x1b[0m\x1b[36m▅\x1b[0m \x1b[34mmin 1\x1b[0m \x1b[1;32mmax 5\x1b[0m\n"
    );
    // Without colour the words carry the extremes.
    assert_eq!(render(&no_color(40), &s), "▁█▅ min 1 max 5\n");
    let t = Sparkline::new([1.0, 5.0, 3.0]).threshold(4.0);
    assert_eq!(
        render(&color(40), &t),
        "\x1b[36m▁\x1b[0m\x1b[1;31m█\x1b[0m\x1b[36m▅\x1b[0m \x1b[1;31m1 > 4\x1b[0m\n"
    );
    assert_eq!(render(&no_color(40), &t), "▁█▅ 1 > 4\n");
}

#[test]
fn sparkline_measures_one_cell_per_value() {
    let console = plain(80);
    let m = |s: &Sparkline| {
        let m = s.measure(&console, &console.options());
        (m.minimum, m.maximum)
    };
    assert_eq!(m(&Sparkline::new(VALUES)), (4, 12));
    assert_eq!(m(&Sparkline::new(VALUES).charset(Charset::Braille)), (4, 6));
    assert_eq!(m(&Sparkline::new(VALUES).min_max(true)), (4, 12 + 13));
    assert_eq!(m(&Sparkline::new([1.0, 2.0])), (2, 2));
}

#[test]
fn sparkline_resamples_by_bucket_mean() {
    // Twelve values in six cells: each cell is the mean of two.
    let s = Sparkline::new(VALUES);
    let out = render(&plain(6), &s);
    let means: Vec<f64> = VALUES.chunks(2).map(|c| (c[0] + c[1]) / 2.0).collect();
    let expected = render(&plain(40), &Sparkline::new(means.clone()).range(3.0, 15.0));
    assert_eq!(out, expected);
    assert_eq!(cell_len(out.trim_end()), 6);
    // The summary goes before any data does.
    let with = Sparkline::new(VALUES).min_max(true);
    assert_eq!(render(&plain(12), &with), "▁▂▂▄▆▅▃▆█▇▅▃\n");
    assert_eq!(render(&plain(25), &with), "▁▂▂▄▆▅▃▆█▇▅▃ min 3 max 15\n");
}

#[test]
fn sparkline_degenerate_data() {
    // All equal sits mid-height; all zero at the bottom of 0..1.
    assert_eq!(render(&plain(10), &Sparkline::new([5.0; 4])), "▅▅▅▅\n");
    assert_eq!(render(&plain(10), &Sparkline::new([0.0; 4])), "▁▁▁▁\n");
    // NaN and infinities are gaps.
    assert_eq!(
        render(
            &plain(10),
            &Sparkline::new([1.0, f64::NAN, 3.0, f64::INFINITY, 2.0])
        ),
        "▁ █ ▅\n"
    );
    // Nothing to draw: nothing is printed, not a blank line.
    assert_eq!(render(&plain(10), &Sparkline::new([])), "");
    // Negative values.
    assert_eq!(
        render(&plain(10), &Sparkline::new([-4.0, 0.0, 4.0])),
        "▁▅█\n"
    );
    // An explicit range clamps.
    assert_eq!(
        render(&plain(10), &Sparkline::new([5.0, 50.0]).range(0.0, 10.0)),
        "▅█\n"
    );
}

// ------------------------------------------------------------------- bars

#[test]
fn bar_chart_snapshots() {
    let chart = BarChart::new()
        .bar("disk", 75.0)
        .bar("cpu", 33.3)
        .bar("net", 0.5)
        .max(100.0)
        .bar_width(10);
    assert_eq!(
        render(&plain(40), &chart),
        "disk ███████▌     75\ncpu  ███▍       33.3\nnet  ▏           0.5\n"
    );
    assert_eq!(
        render(&plain(40), &chart.clone().charset(Charset::Braille)),
        "disk ⣿⣿⣿⣿⣿⣿⣿⡇     75\ncpu  ⣿⣿⣿⡇       33.3\nnet  ⡇           0.5\n"
    );
    assert_eq!(
        render(&plain(40), &chart.clone().charset(Charset::Ascii)),
        "disk #######=     75\ncpu  ###=       33.3\nnet  =           0.5\n"
    );
    assert_eq!(
        render(&ascii(40), &chart),
        render(&plain(40), &chart.clone().charset(Charset::Ascii))
    );
}

#[test]
fn bar_chart_colour_on_and_off() {
    let chart = BarChart::new()
        .bar("up", 4.0)
        .push(Bar::new("down", -2.0))
        .push(Bar::new("hot", 3.0).style("chart.over"))
        .bar_width(6);
    assert_eq!(
        render(&color(40), &chart),
        "up     \x1b[36m████\x1b[0m  4\n\
         down \x1b[35m██\x1b[0m     -2\n\
         hot    \x1b[1;31m███\x1b[0m   3\n"
    );
    // Without colour, position and sign carry the meaning.
    assert_eq!(
        render(&no_color(40), &chart),
        "up     ████  4\ndown ██     -2\nhot    ███   3\n"
    );
}

#[test]
fn bar_chart_shrinks_values_then_labels() {
    let chart = BarChart::new()
        .bar("requests", 100.0)
        .bar("errors", 25.0)
        .bar_width(20);
    assert_eq!(
        render(&plain(40), &chart),
        "requests ████████████████████ 100\nerrors   █████                 25\n"
    );
    // Bar shrinks first.
    assert_eq!(
        render(&plain(20), &chart),
        "requests ███████ 100\nerrors   █▊       25\n"
    );
    // Then values go.
    assert_eq!(render(&plain(13), &chart), "requests ████\nerrors   █   \n");
    // Then labels are cut.
    assert_eq!(render(&plain(9), &chart), "req… ████\nerr… █   \n");
    assert_eq!(render(&plain(3), &chart), "███\n▊  \n");
    assert_eq!(render(&plain(1), &chart), "█\n▎\n");
}

#[test]
fn bar_chart_measures_to_content() {
    let console = plain(80);
    let chart = BarChart::new().bar("a", 1.0).bar("bb", 2.0).bar_width(10);
    let m = chart.measure(&console, &console.options());
    assert_eq!((m.minimum, m.maximum), (4, 2 + 1 + 10 + 1 + 1));
    let empty = BarChart::new();
    assert_eq!(render(&plain(40), &empty), "no data\n");
    assert_eq!(render(&plain(4), &empty), "no …\n");
    assert_eq!(render(&ascii(4), &empty), "no .\n");
}

// ---------------------------------------------------------- vertical bars

fn weekly() -> BarChart {
    BarChart::from_pairs([("mon", 3.0), ("tue", 7.25), ("wed", 5.5), ("thu", 0.0)])
        .orientation(Orientation::Vertical)
        .range(0.0, 8.0)
        .bar_width(4)
}

#[test]
fn vertical_bar_snapshots() {
    // Two units a row: 7.25 is three rows and five eighths.
    assert_eq!(
        render(&plain(40), &weekly()),
        concat!(
            "     7.25          \n",
            "     ▅▅▅  5.5      \n",
            " 3   ███  ▆▆▆      \n",
            "▄▄▄  ███  ███      \n",
            "███  ███  ███   0  \n",
            "mon  tue  wed  thu \n",
        )
    );
    assert_eq!(
        render(&plain(40), &weekly().charset(Charset::Braille)),
        concat!(
            "     7.25          \n",
            "     ⣤⣤⣤  5.5      \n",
            " 3   ⣿⣿⣿  ⣿⣿⣿      \n",
            "⣤⣤⣤  ⣿⣿⣿  ⣿⣿⣿      \n",
            "⣿⣿⣿  ⣿⣿⣿  ⣿⣿⣿   0  \n",
            "mon  tue  wed  thu \n",
        )
    );
    assert_eq!(
        render(&plain(40), &weekly().charset(Charset::Ascii)),
        concat!(
            "     7.25          \n",
            "     ...  5.5      \n",
            " 3   ###  ###      \n",
            "...  ###  ###      \n",
            "###  ###  ###   0  \n",
            "mon  tue  wed  thu \n",
        )
    );
    assert_eq!(
        render(&ascii(40), &weekly()),
        render(&plain(40), &weekly().charset(Charset::Ascii))
    );
}

#[test]
fn vertical_bars_colour_on_and_off() {
    let chart = BarChart::new()
        .bar("up", 4.0)
        .push(Bar::new("down", -2.0))
        .push(Bar::new("hot", 3.0).style("chart.over"))
        .orientation(Orientation::Vertical)
        .bar_width(3);
    assert_eq!(
        render(&color(40), &chart),
        concat!(
            " 4         3  \n",
            "\x1b[36m███\x1b[0m       \x1b[1;31m▄▄▄\x1b[0m \n",
            "\x1b[36m███\x1b[0m       \x1b[1;31m███\x1b[0m \n",
            "     \x1b[35m███\x1b[0m      \n",
            "      -2      \n",
            " up  down hot \n",
        )
    );
    // Without colour, height, the side of zero and the written value
    // carry it.
    assert_eq!(
        render(&no_color(40), &chart),
        concat!(
            " 4         3  \n",
            "███       ▄▄▄ \n",
            "███       ███ \n",
            "     ███      \n",
            "      -2      \n",
            " up  down hot \n",
        )
    );
}

#[test]
fn vertical_bars_shrink_values_labels_then_gaps() {
    let chart = BarChart::from_pairs([("requests", 100.0), ("errors", 25.0), ("drops", 12345.0)])
        .orientation(Orientation::Vertical)
        .bar_width(2);
    // Slots as wide as the widest label or value.
    let full = concat!(
        "                   12.3k  \n",
        "  100       25      ███   \n",
        "  ▁▁▁      ▁▁▁      ███   \n",
        "requests  errors   drops  \n",
    );
    assert_eq!(render(&plain(40), &chart), full);
    assert_eq!(render(&plain(26), &chart), full);
    // Values go first, then labels are cut, then dropped.
    assert_eq!(
        render(&plain(20), &chart),
        concat!(
            "               ███  \n",
            " ▁▁▁    ▁▁▁    ███  \n",
            "reque… errors drops \n",
        )
    );
    assert_eq!(render(&plain(8), &chart), "      ██\n▁▁ ▁▁ ██\nr… e… d…\n");
    assert_eq!(render(&plain(5), &chart), "    █\n▁ ▁ █\n");
    // Then the gaps, then the bars that do not fit.
    assert_eq!(render(&plain(3), &chart), "  █\n▁▁█\n");
    assert_eq!(render(&plain(2), &chart), "  \n▁▁\n");
    let m = chart.measure(&plain(80), &plain(80).options());
    assert_eq!((m.minimum, m.maximum), (3, 3 * 8 + 2));
}

// -------------------------------------------------------------- histogram

#[test]
fn histogram_bins_values() {
    let values = [1.0, 2.0, 2.5, 3.0, 7.0, 8.0, 9.5, f64::NAN, 4.0];
    let h = Histogram::new(values).bins(4).bar_width(8);
    // 8.5 / 4 bins rounds up to a bin width of 2.5.
    assert_eq!(h.edges(), vec![0.0, 2.5, 5.0, 7.5, 10.0]);
    assert_eq!(h.counts().iter().sum::<usize>(), 8);
    assert_eq!(
        render(&plain(40), &h),
        "[0, 2.5)  █████▍   2\n[2.5, 5)  ████████ 3\n[5, 7.5)  ██▋      1\n[7.5, 10] █████▍   2\n"
    );
    assert_eq!(
        render(&plain(40), &h.clone().charset(Charset::Ascii)),
        "[0, 2.5)  #####=   2\n[2.5, 5)  ######## 3\n[5, 7.5)  ##=      1\n[7.5, 10] #####=   2\n"
    );
    assert_eq!(
        render(&plain(40), &h.clone().charset(Charset::Braille)),
        "[0, 2.5)  ⣿⣿⣿⣿⣿⡇   2\n[2.5, 5)  ⣿⣿⣿⣿⣿⣿⣿⣿ 3\n[5, 7.5)  ⣿⣿⡇      1\n[7.5, 10] ⣿⣿⣿⣿⣿⡇   2\n"
    );
    let ranged = Histogram::new(values).bins(2).range(0.0, 10.0).bar_width(4);
    assert_eq!(ranged.counts(), vec![5, 3]);
    assert_eq!(
        render(&no_color(40), &ranged),
        "[0, 5)  ████ 5\n[5, 10] ██▍  3\n"
    );
    assert!(render(&color(40), &ranged).contains("\x1b[36m████\x1b[0m"));
    assert_eq!(render(&plain(40), &Histogram::new([])), "no data\n");
    assert_eq!(
        Histogram::new([5.0; 3])
            .bins(2)
            .counts()
            .iter()
            .sum::<usize>(),
        3
    );
}

// ---------------------------------------------------------- line, scatter

#[test]
fn line_chart_braille_in_colour() {
    let out = render(&color(30), &line_chart());
    assert_eq!(
        strip_ansi(&out),
        concat!(
            "8 ┤                   ⢀⡠⢄⣀⡀   \n",
            "6 ┤⠠⢄⣀⡀        ⡠⢄⣀⡀ ⡠⠔⠁   ⠈⠉  \n",
            "4 ┤   ⢈⡩⣉⠉⠉⠉⠒⡤⣊   ⠈⠉          \n",
            "2 ┤ ⡠⠔⠁  ⠉⠒⠤⠊  ⠉⠑⠒⠢⠤⠤⠤⠤⠤⢄⣀⡀   \n",
            "0 ┤⠈                      ⠈⠉  \n",
            "  └┬───┬───┬───┬───┬───┬───┬──\n",
            "   0   1   2   3   4   5   6  \n",
            "● rx  ◆ tx                    \n",
        )
    );
    // Each series is drawn in its own colour, and the legend matches.
    assert!(out.contains("\x1b[36m●\x1b[0m rx"));
    assert!(out.contains("\x1b[35m◆\x1b[0m tx"));
}

#[test]
fn line_chart_without_colour_uses_markers() {
    // Braille dots cannot tell two series apart without colour.
    assert_eq!(
        render(&no_color(30), &line_chart()),
        concat!(
            "8 ┤                   ●●●     \n",
            "6 ┤◆◆         ●●●   ●●   ●●●  \n",
            "4 ┤  ◆◆◆◆◆◆◆◆●   ●●●          \n",
            "2 ┤ ●●   ●●● ◆◆◆◆◆◆◆◆◆◆◆◆     \n",
            "0 ┤●                     ◆◆◆  \n",
            "  └┬───┬───┬───┬───┬───┬───┬──\n",
            "   0   1   2   3   4   5   6  \n",
            "● rx  ◆ tx                    \n",
        )
    );
    assert_eq!(
        render(&plain(30), &line_chart()),
        render(&no_color(30), &line_chart())
    );
    // One series stays in Braille.
    let one = LineChart::new()
        .series(Series::from_values("rx", [1.0, 4.0, 2.0, 6.0]))
        .height(2)
        .legend(false);
    assert_eq!(
        render(&plain(16), &one),
        concat!(
            "10 ┤          ⢀⡀\n",
            " 0 ┤⠐⠒⠊⠉⠉⠉⠒⠒⠊⠉⠁ \n",
            "   └┬──────┬────\n",
            "    0      2    \n",
        )
    );
}

#[test]
fn line_chart_ascii_and_blocks() {
    assert_eq!(
        render(&ascii(30), &line_chart()),
        concat!(
            "8 +                   ***     \n",
            "6 +++         ***   **   ***  \n",
            "4 +  ++++++++*   ***          \n",
            "2 + **   *** ++++++++++++     \n",
            "0 +*                     +++  \n",
            "  ++---+---+---+---+---+---+--\n",
            "   0   1   2   3   4   5   6  \n",
            "* rx  + tx                    \n",
        )
    );
    assert_eq!(
        strip_ansi(&render(&color(30), &line_chart().charset(Charset::Blocks))),
        render(&no_color(30), &line_chart())
    );
}

#[test]
fn scatter_chart() {
    let chart = LineChart::new()
        .series(Series::scatter(
            "a",
            [(0.0, 0.0), (1.0, 1.0), (2.0, 4.0), (3.0, 9.0)],
        ))
        .series(
            Series::line("b", [(0.0, 9.0), (3.0, 0.0)])
                .kind(SeriesKind::Scatter)
                .marker('#'),
        )
        .height(3)
        .y_format(ValueFormat::Fixed(1));
    assert_eq!(
        render(&ascii(24), &chart),
        concat!(
            "10.0 +#              *  \n",
            "     |          *       \n",
            " 0.0 +*    *         #  \n",
            "     ++----+----+----+--\n",
            "      0    1    2    3  \n",
            "* a  # b                \n",
        )
    );
    // Braille scatter: one dot per point, each series in its colour.
    let braille = render(&color(24), &chart.clone().charset(Charset::Braille));
    assert!(braille.contains("\x1b[36m⠂\x1b[0m"), "{braille:?}");
    assert!(braille.contains("\x1b[35m⠠\x1b[0m"), "{braille:?}");
}

#[test]
fn line_chart_degenerate_data() {
    let empty = LineChart::new().series(Series::from_values("x", []));
    assert_eq!(render(&plain(20), &empty), "no data\n");
    let nan = LineChart::new().series(Series::from_values("x", [f64::NAN, f64::INFINITY]));
    assert_eq!(render(&plain(20), &nan), "no data\n");
    let flat = LineChart::new()
        .series(Series::from_values("zero", [0.0, 0.0, 0.0]))
        .height(2)
        .charset(Charset::Ascii);
    assert_eq!(
        render(&plain(16), &flat),
        concat!(
            "1 +             \n",
            "0 +*************\n",
            "  ++-----+-----+\n",
            "   0     1     2\n",
            "* zero          \n",
        )
    );
    let single = LineChart::new()
        .series(Series::from_values("one", [-3.0]))
        .height(2)
        .charset(Charset::Ascii);
    assert_eq!(
        render(&plain(16), &single),
        concat!(
            "  0 +*          \n",
            "-10 +           \n",
            "    ++---------+\n",
            "     0         1\n",
            "* one           \n",
        )
    );
    // A NaN breaks a line.
    let gap = LineChart::new()
        .series(Series::from_values("gap", [1.0, 2.0, f64::NAN, 2.0, 1.0]))
        .height(2)
        .legend(false)
        .charset(Charset::Ascii);
    assert_eq!(
        render(&plain(16), &gap),
        concat!(
            "2 +  **     **  \n",
            "1 +**         **\n",
            "  ++-----+-----+\n",
            "   0     2     4\n",
        )
    );
}

/// The value a chart label writes (`1.2k` is 1200).
fn read_label(label: &str) -> f64 {
    let (number, scale) = match label.chars().last() {
        Some('k') => (&label[..label.len() - 1], 1e3),
        Some('M') => (&label[..label.len() - 1], 1e6),
        _ => (label, 1.0),
    };
    number.parse::<f64>().expect(label) * scale
}

/// Read a rendered line chart's axes: `(row, value)` of each y label, the
/// columns of the x ticks, and the x labels.
fn axis_labels(out: &str) -> (Vec<(usize, f64)>, Vec<usize>, Vec<String>) {
    let lines: Vec<Vec<char>> = out.lines().map(|l| l.chars().collect()).collect();
    let rule = lines
        .iter()
        .position(|l| {
            l.contains(&'└') || l.iter().collect::<String>().trim_start().starts_with("++")
        })
        .expect("an x axis");
    let corner = lines[rule].iter().position(|c| *c != ' ').unwrap();
    let mut rows = Vec::new();
    for (row, line) in lines[..rule].iter().enumerate() {
        let label: String = line[..corner].iter().collect();
        if label.trim().is_empty() {
            assert!(matches!(line[corner], '│' | '|'), "{out}");
        } else {
            assert!(matches!(line[corner], '┤' | '+'), "{out}");
            rows.push((row, read_label(label.trim())));
        }
    }
    let ticks: Vec<usize> = lines[rule]
        .iter()
        .enumerate()
        .skip(corner + 1)
        .filter(|(_, c)| matches!(c, '┬' | '+'))
        .map(|(i, _)| i)
        .collect();
    let labels: Vec<String> = lines[rule + 1]
        .iter()
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    (rows, ticks, labels)
}

fn all_equal(gaps: &[usize]) -> bool {
    gaps.windows(2).all(|w| w[0] == w[1])
}

fn progression(values: &[f64]) -> bool {
    let steps: Vec<f64> = values.windows(2).map(|w| w[1] - w[0]).collect();
    steps
        .iter()
        .all(|s| (s - steps[0]).abs() <= 1e-9 * steps[0].abs().max(1.0))
}

#[test]
fn axis_labels_are_evenly_spaced_and_exact() {
    let wave: Vec<(f64, f64)> = (0..90)
        .map(|i| (i as f64 * 0.7, 37.0 + 41.0 * (i as f64 / 9.0).sin()))
        .collect();
    let datasets: Vec<(&str, Vec<(f64, f64)>)> = vec![
        ("wave", wave),
        ("small", vec![(0.0, 0.012), (1.0, 0.04), (2.0, 0.027)]),
        ("negative", vec![(-5.0, -30.0), (5.0, 12.5), (15.0, -2.0)]),
        ("large", vec![(1990.0, 1_200.0), (2025.0, 86_000.0)]),
        ("flat", vec![(0.0, 4.0), (1.0, 4.0)]),
    ];
    // With a fixed y range every row has a known value.
    let fixed = [
        None,
        Some((0.0, 100.0)),
        Some((-1.0, 1.0)),
        Some((0.0, 3.0)),
    ];
    for (name, points) in &datasets {
        for range in fixed {
            for height in 4..=20 {
                for (console, charset) in [
                    (plain(60), Charset::Braille),
                    (ascii(60), Charset::Ascii),
                    (plain(37), Charset::Braille),
                ] {
                    let mut chart = LineChart::new()
                        .series(Series::line(*name, points.clone()))
                        .height(height)
                        .charset(charset);
                    if let Some((lo, hi)) = range {
                        chart = chart.y_range(lo, hi);
                    }
                    let out = render(&console, &chart);
                    let (rows, ticks, labels) = axis_labels(&out);
                    let context = format!("{name} {range:?} height {height}\n{out}");

                    // Y: two labels or more, one on the bottom row, on
                    // evenly spaced rows and evenly spaced in value.
                    assert!(rows.len() >= 2, "{context}");
                    assert_eq!(rows.last().unwrap().0, height - 1, "{context}");
                    let gaps: Vec<usize> = rows.windows(2).map(|w| w[1].0 - w[0].0).collect();
                    assert!(all_equal(&gaps), "uneven y labels: {context}");
                    let values: Vec<f64> = rows.iter().map(|r| r.1).collect();
                    assert!(progression(&values), "y labels: {context}");
                    // Each label is exactly the value of its row.
                    if let Some((lo, hi)) = range {
                        let unit = (hi - lo) / (height - 1) as f64;
                        for (row, value) in &rows {
                            let own = lo + (height - 1 - row) as f64 * unit;
                            assert!((value - own).abs() < 1e-9, "row {row}: {context}");
                        }
                    }

                    // X: every tick labelled, on evenly spaced columns.
                    assert!(ticks.len() >= 2, "{context}");
                    assert_eq!(ticks.len(), labels.len(), "{context}");
                    let gaps: Vec<usize> = ticks.windows(2).map(|w| w[1] - w[0]).collect();
                    assert!(all_equal(&gaps), "uneven x labels: {context}");
                    let values: Vec<f64> = labels.iter().map(|l| read_label(l)).collect();
                    assert!(progression(&values), "x labels: {context}");
                }
            }
        }
    }
}

#[test]
fn default_height_fits_its_labels() {
    // Without `.height`, 0..100 takes 9 rows: a label every 25, two rows
    // apart.
    let chart = LineChart::new()
        .series(Series::from_values("p", [0.0, 50.0, 100.0]))
        .y_range(0.0, 100.0)
        .legend(false)
        .charset(Charset::Ascii);
    let out = render(&plain(30), &chart);
    let (rows, _, _) = axis_labels(&out);
    assert_eq!(
        rows,
        [(0, 100.0), (2, 75.0), (4, 50.0), (6, 25.0), (8, 0.0)],
        "{out}"
    );
}

// ------------------------------------------------------------ properties

fn every_chart() -> Vec<(&'static str, Box<dyn Renderable + Send>)> {
    let mut out: Vec<(&'static str, Box<dyn Renderable + Send>)> = [
        Charset::Auto,
        Charset::Blocks,
        Charset::Braille,
        Charset::Ascii,
    ]
    .into_iter()
    .flat_map(charts_for)
    .collect();
    out.extend(ratatui_charts());
    out
}

/// The charts laid out as ratatui's (0.0.19 gap batch C), with wide text,
/// gaps and every option at once.
fn ratatui_charts() -> Vec<(&'static str, Box<dyn Renderable + Send>)> {
    let wave: Vec<(f64, f64)> = (0..40)
        .map(|i| (i as f64, (i as f64 / 5.0).sin() * 10.0))
        .collect();
    vec![
        (
            "fill-gauge",
            Box::new(
                FillGauge::new(0.42)
                    .label("下载 42.00%")
                    .style("magenta on black italic bold")
                    .unicode(true)
                    .height(3),
            ),
        ),
        (
            "line-gauge",
            Box::new(
                LineGauge::new(0.7)
                    .label("Downloading: 70%")
                    .line(LineSet::Thick)
                    .symbols('▰', '▱'),
            ),
        ),
        (
            "area-chart",
            Box::new(
                Chart::new(vec![
                    Dataset::new(wave.clone())
                        .name("wave 波")
                        .graph_type(GraphType::Area)
                        .fill_to(-2.0)
                        .marker(Marker::Octant),
                ])
                .x_axis(
                    Axis::default()
                        .bounds(0.0, 40.0)
                        .labels(Labels::Markup(vec![
                            "[b]0[/]".into(),
                            "二十".into(),
                            "[b]40[/]".into(),
                        ]))
                        .labels_align(rich::HorizontalAlign::Right),
                )
                .y_axis(
                    Axis::default()
                        .bounds(-10.0, 10.0)
                        .labels(Labels::Auto(3))
                        .labels_align(rich::HorizontalAlign::Center),
                )
                .height(6),
            ),
        ),
        (
            "map-canvas",
            Box::new(
                Canvas::new()
                    .x_bounds(-180.0, 180.0)
                    .y_bounds(-90.0, 90.0)
                    .height(5)
                    .marker(Marker::Sextant)
                    .background("on grey11")
                    .paint(|p| {
                        p.map(MapResolution::Low, "green");
                        p.marker(Marker::Quadrant);
                        p.point(151.2, -33.9, "red");
                        p.print(140.0, -40.0, "シドニー", "bold");
                    }),
            ),
        ),
        (
            "tall-sparkline",
            Box::new(
                Sparkline::optional(
                    (0..60).map(|i| (i % 7 != 3).then(|| (i as f64 / 4.0).cos() * 50.0)),
                )
                .rows(3)
                .direction(Direction::RightToLeft)
                .absent("░", "red")
                .styles(vec![Some("green".into()); 30])
                .levels(Levels::Three)
                .min_max(true),
            ),
        ),
        (
            "grouped-bars",
            Box::new(
                BarChart::new()
                    .group(
                        BarGroup::new("一月 January")
                            .bar(
                                Bar::new("BITE", 8500.0)
                                    .text("8.5M 百万")
                                    .value_style("bold"),
                            )
                            .bar(Bar::new("TART", 6500.0).label_style("red")),
                    )
                    .group(BarGroup::new("Feb").bar(Bar::new("BITE", -900.0)))
                    .thickness(2)
                    .bar_gap(1)
                    .group_gap(2)
                    .values_inside(true),
            ),
        ),
        (
            "grouped-vertical",
            Box::new(
                BarChart::new()
                    .group(
                        BarGroup::new("Q1 第一")
                            .bar(Bar::new("Mon", 76.0).text("76°"))
                            .bar(Bar::new("Tue", -12.0).text("日本語")),
                    )
                    .group(BarGroup::new("Q2").bar(Bar::new("Wed", 30.0)))
                    .orientation(Orientation::Vertical)
                    .thickness(4)
                    .bar_gap(2)
                    .group_gap(3)
                    .values_inside(true)
                    .label_style("yellow")
                    .value_style("black on green"),
            ),
        ),
    ]
}

/// A chart, a canvas, a vertical bar chart, a sparkline and a fill gauge
/// take the height they are given (C0); their own height wins.
#[test]
fn charts_fill_the_height_they_are_given() {
    let console = plain(40);
    let given = console.options().update_height(7);
    let charts: Vec<(&str, Box<dyn Renderable + Send>)> = vec![
        (
            "chart",
            Box::new(
                Chart::new(vec![Dataset::new([(0.0, 0.0), (1.0, 1.0)])])
                    .x_axis(Axis::default().labels(Labels::Auto(2)))
                    .y_axis(Axis::default().labels(Labels::Auto(2))),
            ),
        ),
        ("canvas", Box::new(Canvas::new())),
        (
            "vertical bars",
            Box::new(
                BarChart::from_pairs([("a", 3.0), ("b", -1.0)]).orientation(Orientation::Vertical),
            ),
        ),
        ("sparkline", Box::new(Sparkline::new(VALUES))),
        ("fill gauge", Box::new(FillGauge::new(0.5))),
    ];
    for (name, chart) in &charts {
        let lines = console.render_lines(chart.as_ref(), &given, false);
        assert_eq!(lines.len(), 7, "{name}");
        let drawn = lines.iter().filter(|l| !l.is_empty()).count();
        assert_eq!(drawn, 7, "{name} draws every row");
    }
    // Without a height they keep their defaults: 15, 10, 8 rows of bars
    // and their labels and values, one and one.
    let heights: Vec<usize> = charts
        .iter()
        .map(|(_, chart)| console.render_export(chart.as_ref()).lines().count())
        .collect();
    assert_eq!(heights, vec![15, 10, 11, 1, 1]);
    // Their own heights win.
    let own: Vec<(&str, Box<dyn Renderable + Send>)> = vec![
        ("chart", Box::new(Chart::default().height(3))),
        ("canvas", Box::new(Canvas::new().height(3))),
        (
            "vertical bars",
            Box::new(
                BarChart::from_pairs([("a", 3.0)])
                    .orientation(Orientation::Vertical)
                    .show_values(false)
                    .bar_width(2),
            ),
        ),
        ("sparkline", Box::new(Sparkline::new(VALUES).rows(3))),
        ("fill gauge", Box::new(FillGauge::new(0.5).height(3))),
    ];
    for (name, chart) in &own {
        let lines = console.render_lines(chart.as_ref(), &given, false);
        let drawn = lines.iter().filter(|l| !l.is_empty()).count();
        assert_eq!(drawn, 3, "{name}");
    }
}

fn charts_for(charset: Charset) -> Vec<(&'static str, Box<dyn Renderable + Send>)> {
    let long: Vec<f64> = (0..300).map(|i| ((i as f64) / 7.0).sin() * 100.0).collect();
    let mut out: Vec<(&'static str, Box<dyn Renderable + Send>)> = Vec::new();
    {
        out.push((
            "sparkline",
            Box::new(
                Sparkline::new(long.clone())
                    .charset(charset)
                    .min_max(true)
                    .threshold(50.0),
            ),
        ));
        out.push((
            "sparkline-empty",
            Box::new(Sparkline::new([]).charset(charset)),
        ));
        out.push((
            "bars",
            Box::new(
                BarChart::new()
                    .bar("a rather long label", 1234.5)
                    .bar("日本語", -300.0)
                    .bar("nan", f64::NAN)
                    .bar("zero", 0.0)
                    .charset(charset),
            ),
        ));
        out.push(("bars-empty", Box::new(BarChart::new().charset(charset))));
        out.push((
            "vertical-bars",
            Box::new(
                BarChart::new()
                    .bar("a rather long label", 1234.5)
                    .bar("日本語", -300.0)
                    .bar("nan", f64::NAN)
                    .bar("zero", 0.0)
                    .bar("tiny", 0.01)
                    .orientation(Orientation::Vertical)
                    .charset(charset),
            ),
        ));
        out.push((
            "vertical-histogram",
            Box::new(
                Histogram::new(long.clone())
                    .bins(12)
                    .orientation(Orientation::Vertical)
                    .charset(charset),
            ),
        ));
        out.push((
            "histogram",
            Box::new(Histogram::new(long.clone()).bins(12).charset(charset)),
        ));
        out.push((
            "line",
            Box::new(
                LineChart::new()
                    .series(Series::from_values(
                        "sine wave with a long name",
                        long.clone(),
                    ))
                    .series(Series::scatter("points", [(10.0, 5.0), (200.0, -80.0)]))
                    .series(Series::from_values("系列", [1e6, -1e6]))
                    .height(5)
                    .charset(charset),
            ),
        ));
        out.push(("line-empty", Box::new(LineChart::new().charset(charset))));
    }
    out.extend(kpi_charts_for(charset, &long));
    out
}

/// Workstream 2's renderables, with long and wide labels, NaN and empty data.
fn kpi_charts_for(
    charset: Charset,
    long: &[f64],
) -> Vec<(&'static str, Box<dyn Renderable + Send>)> {
    let gauge = || {
        Gauge::new("a rather long gauge label", 72.0)
            .range(0.0, 100.0)
            .target(80.0)
            .band(Band::new(60.0, "ok"))
            .band(Band::new(85.0, "日本語"))
            .band(Band::new(100.0, "critical").style("chart.critical"))
            .unit("%")
            .charset(charset)
    };
    let matrix = StatusMatrix::new()
        .state(State::new("blocked", '⊘', '#', "magenta"))
        .columns(["ubuntu-latest", "日本語", "w"])
        .row("a long row label", ["pass", "fail", "skip"])
        .row("x", ["flaky", "blocked", "mystery"])
        .row("short", ["pass"])
        .charset(charset);
    let headers: Vec<String> = (0..48).map(|h| format!("{h:02}")).collect();
    let heatmap = Heatmap::new()
        .columns(headers)
        .row("series one", long.iter().take(48).copied())
        .row("日本", long.iter().skip(48).take(40).copied())
        .row("gaps", [f64::NAN, 1.0, f64::INFINITY])
        .charset(charset);
    let card = KpiCard::new("Requests per second", 12_400.0)
        .unit("/s")
        .previous(11_430.0)
        .caption("vs last week")
        .trend(long.iter().copied())
        .status(Status::Critical)
        .charset(charset);
    let timeline = Timeline::new()
        .span("compile the workspace", 0.0, 42.0)
        .span("test", 30.0, 95.0)
        .span("test", 40.0, 60.0)
        .span("日本語", 1000.0, 1001.0)
        .span("nan", f64::NAN, 3.0)
        .milestone("release candidate", 1002.0)
        .milestone("start", 0.0)
        .unit("s")
        .charset(charset);
    vec![
        ("gauge", Box::new(gauge())),
        ("gauge-full", Box::new(gauge().full_width(true))),
        (
            "gauge-nan",
            Box::new(Gauge::new("", f64::NAN).charset(charset)),
        ),
        (
            "bullet",
            Box::new(
                BulletChart::new()
                    .gauge(gauge())
                    .gauge(Gauge::new("x", -5.0).target(f64::NAN))
                    .charset(charset),
            ),
        ),
        (
            "bullet-full",
            Box::new(
                BulletChart::new()
                    .gauge(gauge())
                    .full_width(true)
                    .charset(charset),
            ),
        ),
        (
            "bullet-empty",
            Box::new(BulletChart::new().charset(charset)),
        ),
        ("matrix", Box::new(matrix)),
        (
            "matrix-empty",
            Box::new(StatusMatrix::new().charset(charset)),
        ),
        ("heatmap", Box::new(heatmap)),
        ("heatmap-empty", Box::new(Heatmap::new().charset(charset))),
        ("card", Box::new(card.clone())),
        ("card-expand", Box::new(card.clone().expand(true))),
        (
            "card-plain",
            Box::new(KpiCard::new("", f64::NAN).border(false).charset(charset)),
        ),
        ("timeline", Box::new(timeline.clone())),
        ("timeline-flat", Box::new(timeline.compress(false))),
        (
            "timeline-point",
            Box::new(Timeline::new().span("p", 5.0, 5.0).charset(charset)),
        ),
        ("timeline-empty", Box::new(Timeline::new().charset(charset))),
    ]
}

#[test]
fn no_line_is_wider_than_the_width_given() {
    let charts = every_chart();
    for width in 1..=200 {
        for console in [plain(width), ascii(width), color(width), no_color(width)] {
            for (name, chart) in &charts {
                let out = strip_ansi(&render(&console, chart.as_ref()));
                for line in out.lines() {
                    assert!(
                        cell_len(line) <= width,
                        "{name} at width {width}: {line:?} is {} cells",
                        cell_len(line)
                    );
                }
                if console.ascii_only() {
                    assert!(
                        out.chars().all(|c| (c as u32) < 0x80),
                        "{name} at width {width} is not ASCII: {out:?}"
                    );
                }
                let m = chart.measure(&console, &console.options());
                assert!(
                    m.minimum <= m.maximum && m.maximum <= width,
                    "{name} at {width}: {m:?}"
                );
            }
        }
    }
}

#[test]
fn ascii_charset_on_a_unicode_console_is_ascii() {
    for (name, chart) in charts_for(Charset::Ascii) {
        let out = render(&plain(60), chart.as_ref());
        assert!(out.is_ascii(), "{name}: {out:?}");
    }
}

// ------------------------------------------------------------- containers

#[test]
fn charts_sit_in_table_cells_and_panels() {
    let charts: Vec<(&str, Arc<dyn Renderable + Send + Sync>)> = vec![
        ("spark", Arc::new(Sparkline::new(VALUES))),
        (
            "bars",
            Arc::new(BarChart::new().bar("a", 3.0).bar("b", 1.0).bar_width(8)),
        ),
        (
            "hist",
            Arc::new(Histogram::new(VALUES).bins(3).bar_width(8)),
        ),
        ("line", Arc::new(line_chart().width(24))),
    ];
    for (name, chart) in &charts {
        let mut table = Table::new();
        table.add_column("name");
        table.add_column("chart");
        table.add_row_cells(vec![
            Cell::Markup((*name).into()),
            Cell::Renderable(chart.clone()),
        ]);
        for width in [12, 30, 80] {
            let out = render(&plain(width), &table);
            assert!(
                out.lines().all(|l| cell_len(l) <= width),
                "{name} table {width}:\n{out}"
            );
        }
        // Wide enough that the table itself does not cut "name" with `…`.
        for width in [30, 80] {
            let out = render(&ascii(width), &table);
            assert!(out.is_ascii(), "{name} ascii table:\n{out}");
        }
        let panel = Panel::new(Box::new(ArcChart(chart.clone()))).title(*name);
        for width in [8, 30, 80] {
            let out = render(&plain(width), &panel);
            assert!(
                out.lines().all(|l| cell_len(l) <= width),
                "{name} panel {width}:\n{out}"
            );
        }
    }
    // A sparkline cell keeps its width: one cell per value.
    let mut table = Table::new();
    table.add_column("trend");
    table.add_row_cells(vec![Cell::Renderable(charts[0].1.clone())]);
    assert_eq!(
        render(&plain(80), &table),
        "┏━━━━━━━━━━━━━━┓\n┃ trend        ┃\n┡━━━━━━━━━━━━━━┩\n│ ▁▂▂▄▆▅▃▆█▇▅▃ │\n└──────────────┘\n"
    );
    let panel = Panel::new(Box::new(
        BarChart::new().bar("a", 3.0).bar("b", 1.0).bar_width(6),
    ))
    .title("bars")
    .expand(false);
    assert_eq!(
        render(&plain(80), &panel),
        "╭─── bars ───╮\n│ a ██████ 3 │\n│ b ██     1 │\n╰────────────╯\n"
    );
}

struct ArcChart(Arc<dyn Renderable + Send + Sync>);

impl Renderable for ArcChart {
    fn rich_render(&self, c: &Console, o: &rich::ConsoleOptions) -> Vec<rich::Segment> {
        self.0.rich_render(c, o)
    }
    fn measure(&self, c: &Console, o: &rich::ConsoleOptions) -> rich::measure::Measurement {
        self.0.measure(c, o)
    }
}

#[test]
fn charts_update_in_live() {
    let console = Console::builder()
        .width(30)
        .force_terminal(true)
        .color_system(None)
        .build();
    let mut out = Vec::new();
    let mut live = Live::new(Box::new(Sparkline::new([1.0, 2.0])), console, &mut out);
    live.start();
    live.update(Box::new(Sparkline::new([1.0, 2.0, 3.0])));
    live.update(Box::new(line_chart()));
    live.stop();
    drop(live);
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("▁█"), "{out:?}");
    assert!(out.contains("▁▅█"), "{out:?}");
    assert!(out.contains("● rx  ◆ tx"), "{out:?}");
}

/// Like core's renderables, a chart leaves the newline after its last line
/// to `print`, so printing one is not followed by a blank line.
#[test]
fn printing_a_chart_ends_with_one_newline() {
    for (name, chart) in every_chart() {
        for width in [1, 20, 80] {
            let out = plain(width).render_export(chart.as_ref());
            assert!(!out.ends_with("\n\n"), "{name} at {width}: {out:?}");
        }
    }
}

// ------------------------------------------------------- audit regressions

/// Compact writes `2015` as `2.0k`; an axis over a small span of large
/// values writes its labels in full rather than squashing the data onto a
/// 100-step axis.
#[test]
fn compact_axes_write_large_values_in_full() {
    let years: Vec<(f64, f64)> = (2015..=2024)
        .map(|y| (y as f64, (y - 2010) as f64))
        .collect();
    let chart = LineChart::new()
        .series(Series::line("rev", years))
        .charset(Charset::Ascii)
        .height(6);
    let out = render(&plain(60), &chart);
    assert!(out.contains("2015") && out.contains("2024"), "{out}");
    assert!(!out.contains('k'), "{out}");
    let (x, _, _) = axis_labels(&out);
    assert!(x.len() >= 3, "{out}");

    let ys: Vec<(f64, f64)> = (0..10)
        .map(|i| (i as f64, 1500.0 + i as f64 * 7.0))
        .collect();
    let chart = LineChart::new()
        .series(Series::line("p", ys))
        .charset(Charset::Ascii)
        .height(6);
    let out = render(&plain(60), &chart);
    assert!(out.contains("1500") && !out.contains("1.6k"), "{out}");
    // The y labels name rows evenly, every one written in full.
    let rows: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split_once(" +").map(|(label, _)| label.trim()))
        .filter(|l| !l.is_empty())
        .collect();
    assert!(rows.len() >= 2, "{out}");
    assert!(rows.iter().all(|l| l.parse::<f64>().is_ok()), "{out}");

    let timeline = Timeline::new()
        .span("a", 1200.0, 1290.0)
        .span("b", 1250.0, 1310.0)
        .unit("ms");
    let out = render(&plain(60), &timeline);
    assert!(!out.contains("kms"), "{out}");
    assert!(out.contains("1200ms"), "{out}");

    // Compressed stretches label their ends in full too.
    let timeline = Timeline::new()
        .span("a", 0.0, 1.0)
        .span("b", 1000.0, 1001.0)
        .unit("s");
    let out = render(&plain(40), &timeline);
    assert!(out.contains('≈'), "{out}");
    assert!(!out.contains("ks"), "{out}");
    assert!(out.contains("1000s"), "{out}");
}

#[test]
fn histogram_edges_are_written_exactly() {
    let labels = |h: &Histogram| -> Vec<String> {
        h.to_bar_chart()
            .bars()
            .iter()
            .map(|b| b.label.clone())
            .collect()
    };
    let big = Histogram::new((0..10).map(|i| 1000.0 + i as f64));
    let big = labels(&big);
    assert_eq!(big[0], "[1000, 1001)");
    assert_eq!(big[9], "[1009, 1010]");
    let small = labels(&Histogram::new((1..10).map(|i| i as f64 * 0.001)));
    assert_eq!(small[0], "[0.001, 0.002)");
    for set in [&big, &small] {
        let mut unique = set.clone();
        unique.dedup();
        assert_eq!(unique.len(), set.len(), "{set:?}");
    }
    // One label would be `1.2k`: all are written in full.
    let mixed = labels(&Histogram::new([1000.0, 1500.0]).bins(2));
    assert_eq!(mixed, ["[1000, 1250)", "[1250, 1500]"]);
}

#[test]
fn histogram_counts_match_their_labels() {
    let h = Histogram::new([0.0, 0.3, 1.0]);
    let edges = h.edges();
    assert_eq!(edges[3], 0.3);
    assert_eq!(edges[6], 0.6);
    // 0.3 is in [0.3, 0.4), as its label says.
    assert_eq!(h.counts(), vec![1, 0, 0, 1, 0, 0, 0, 0, 0, 1]);
    let h = Histogram::new([0.0, 0.7, 1.0]);
    assert_eq!(h.counts(), vec![1, 0, 0, 0, 0, 0, 0, 1, 0, 1]);
    // The last bin is closed.
    let h = Histogram::new([0.0, 1.0]).bins(2).range(0.0, 1.0);
    assert_eq!(h.counts(), vec![1, 1]);
}

#[test]
fn fixed_format_clamps_its_decimals() {
    let text = ValueFormat::Fixed(70_000).format(1.5);
    assert!(text.len() < 30, "{text}");
    assert!(text.starts_with("1.5"), "{text}");
    assert_eq!(
        ValueFormat::Fixed(usize::MAX).format(2.0),
        ValueFormat::Fixed(17).format(2.0)
    );
}

#[test]
fn gauge_units_are_ascii_on_an_ascii_console() {
    let gauge = Gauge::new("lat", 30.0)
        .range(0.0, 100.0)
        .target(80.0)
        .band(Band::new(50.0, "ok"))
        .band(Band::new(100.0, "slow"))
        .unit("µs")
        .full_width(true);
    for out in [
        render(&ascii(50), &gauge),
        render(&plain(50), &gauge.clone().charset(Charset::Ascii)),
    ] {
        assert!(out.is_ascii(), "{out}");
        assert!(out.contains("up to 50?s"), "{out}");
    }
}

/// Bounds near `f64::MAX` overflow `max - min`; every chart still draws
/// and labels them, and nothing reads NaN.
#[test]
fn huge_ranges_render_sensibly() {
    let h = Histogram::new([-1e308, 1e308]).bins(3);
    assert!(h.edges().iter().all(|e| e.is_finite()), "{:?}", h.edges());
    assert_eq!(h.counts().iter().sum::<usize>(), 2);
    let h = Histogram::new([-1e308, 1e308]).bins(1);
    assert_eq!(h.edges(), vec![-1e308, 1e308]);

    let charts: Vec<(&str, Box<dyn Renderable + Send>)> = vec![
        ("spark", Box::new(Sparkline::new([-1e308, 0.0, 1e308]))),
        (
            "bar",
            Box::new(
                BarChart::new()
                    .bar("a", 1e308)
                    .bar("b", -1e308)
                    .bar_width(10),
            ),
        ),
        (
            "line",
            Box::new(
                LineChart::new()
                    .series(Series::from_values("s", [-1e308, 0.0, 1e308]))
                    .height(5)
                    .charset(Charset::Ascii),
            ),
        ),
        (
            "line x",
            Box::new(
                LineChart::new()
                    .series(Series::line("s", [(-1e308, 1.0), (0.0, 2.0), (1e308, 3.0)]))
                    .height(5)
                    .charset(Charset::Ascii),
            ),
        ),
        (
            "gauge",
            Box::new(Gauge::new("g", 1e308).range(-1e308, 1e308)),
        ),
        (
            "heat",
            Box::new(Heatmap::new().row("a", [-1e308, 0.0, 1e308])),
        ),
        (
            "timeline",
            Box::new(Timeline::new().span("a", -1e308, 0.0).span("b", 1.0, 1e308)),
        ),
        (
            "histogram",
            Box::new(Histogram::new([-1e308, 1e308]).bins(3)),
        ),
    ];
    for (name, chart) in &charts {
        let out = render(&plain(40), chart.as_ref());
        assert!(
            !out.contains("NaN") && !out.contains("inf"),
            "{name}: {out}"
        );
        for line in out.lines() {
            assert!(cell_len(line) <= 40, "{name}: {out}");
        }
    }
    let spark = render(&plain(20), &Sparkline::new([-1e308, 0.0, 1e308]));
    assert_eq!(spark, render(&plain(20), &Sparkline::new([-1.0, 0.0, 1.0])));
    let bar = render(
        &plain(40),
        &BarChart::new()
            .bar("a", 1e308)
            .bar("b", -1e308)
            .bar_width(10),
    );
    assert!(bar.contains("█████"), "{bar}");
    let line = render(
        &plain(40),
        &LineChart::new()
            .series(Series::from_values("s", [-1e308, 0.0, 1e308]))
            .height(5)
            .charset(Charset::Ascii),
    );
    assert!(
        line.contains(" 1.0e308 +") && line.contains("-1.0e308 +"),
        "{line}"
    );
    let timeline = render(
        &plain(40),
        &Timeline::new().span("a", -1e308, 0.0).span("b", 1.0, 1e308),
    );
    assert!(timeline.contains("e308"), "{timeline}");
    let heat = render(&plain(40), &Heatmap::new().row("a", [-1e308, 0.0, 1e308]));
    assert!(!heat.contains("99999"), "{heat}");
}

#[test]
fn huge_sizes_do_not_overflow() {
    let console = plain(40);
    let options = console.options();
    let m = BarChart::new()
        .bar("a", 1.0)
        .bar_width(usize::MAX)
        .measure(&console, &options);
    assert_eq!(m.maximum, 40);
    let m = Gauge::new("a", 1.0)
        .bar_width(usize::MAX)
        .measure(&console, &options);
    assert_eq!(m.maximum, 40);
    let m = BulletChart::new()
        .gauge(Gauge::new("a", 1.0))
        .bar_width(usize::MAX)
        .measure(&console, &options);
    assert_eq!(m.maximum, 40);
    let m = Heatmap::new()
        .row("a", [1.0, 2.0])
        .cell_width(usize::MAX)
        .measure(&console, &options);
    assert_eq!(m.maximum, 40);
    let vertical = BarChart::new()
        .bar("a", 1.0)
        .orientation(Orientation::Vertical)
        .bar_width(usize::MAX);
    let out = render(&console, &vertical);
    assert!(out.lines().count() <= usize::from(u16::MAX) + 2);
    let line = LineChart::new()
        .series(Series::from_values("s", [1.0, 2.0]))
        .height(usize::MAX)
        .charset(Charset::Ascii);
    let out = render(&console, &line);
    assert!(out.lines().count() <= usize::from(u16::MAX) + 4);
    let canvas = rich_ext::chart::DotCanvas::new(usize::MAX, 2);
    assert!(canvas.width() > 0);
}
