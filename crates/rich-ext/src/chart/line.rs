//! Line and scatter charts on a Braille dot canvas.

use rich::cells::char_cell_width;
use rich::measure::Measurement;
use rich::{Console, ConsoleOptions, Renderable, Segment, Style};

use super::axis::{self, AxisFit, AxisRequest};
use super::canvas::bresenham;
use super::{
    Charset, DotCanvas, Line, Scale, ValueFormat, cells, has_colour, lines_to_segments, series_key,
    theme_style, truncate, user_style,
};

/// Markers per series at cell resolution, in order; they cycle.
const UNICODE_MARKERS: [char; 5] = ['●', '◆', '▲', '■', '○'];
const ASCII_MARKERS: [char; 5] = ['*', '+', 'o', 'x', '.'];

/// The narrowest plot area drawn before the y labels give way.
const MIN_PLOT: usize = 4;
/// The tallest plot drawn, in rows, whatever [`LineChart::height`] asks for.
const MAX_HEIGHT: usize = u16::MAX as usize;

/// How a [`Series`] is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SeriesKind {
    /// Points joined by straight lines; a NaN or infinite value breaks the
    /// line.
    #[default]
    Line,
    /// Points only.
    Scatter,
}

/// One named set of `(x, y)` points in a [`LineChart`].
#[derive(Clone, Debug, PartialEq)]
#[must_use = "builder methods return a new value; it does nothing until it is rendered or used"]
pub struct Series {
    name: String,
    points: Vec<(f64, f64)>,
    kind: SeriesKind,
    style: Option<String>,
    marker: Option<char>,
}

impl Series {
    /// A line through `points`, in the order given.
    pub fn line(name: impl Into<String>, points: impl IntoIterator<Item = (f64, f64)>) -> Self {
        Series {
            name: name.into(),
            points: points.into_iter().collect(),
            kind: SeriesKind::Line,
            style: None,
            marker: None,
        }
    }

    /// Unjoined points.
    pub fn scatter(name: impl Into<String>, points: impl IntoIterator<Item = (f64, f64)>) -> Self {
        Series {
            kind: SeriesKind::Scatter,
            ..Series::line(name, points)
        }
    }

    /// A line through `values` at x = 0, 1, 2, …
    pub fn from_values(name: impl Into<String>, values: impl IntoIterator<Item = f64>) -> Self {
        Series::line(
            name,
            values.into_iter().enumerate().map(|(i, y)| (i as f64, y)),
        )
    }

    /// Draw as a line or as points.
    pub fn kind(mut self, kind: SeriesKind) -> Self {
        self.kind = kind;
        self
    }

    /// The series' colour: a theme key or a definition (default
    /// `chart.series.N`, by position).
    pub fn style(mut self, style: impl Into<String>) -> Self {
        self.style = Some(style.into());
        self
    }

    /// The glyph marking this series at cell resolution and in the legend
    /// (default by position: `●◆▲■○`, or `*+ox.` in ASCII). A marker that is
    /// not one cell wide, or not ASCII on an ASCII console, is replaced by
    /// the default.
    pub fn marker(mut self, marker: char) -> Self {
        self.marker = Some(marker);
        self
    }

    /// The name shown in the legend.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The points.
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }

    /// The same series (its name, kind, colour and marker) through other
    /// `points`: a window of a longer history.
    ///
    /// ```
    /// use rich_ext::chart::Series;
    ///
    /// let all = Series::from_values("load", [1.0, 2.0, 3.0]).style("red");
    /// let last = all.clone().with_points(all.points()[1..].to_vec());
    /// assert_eq!((last.name(), last.points()), ("load", &[(1.0, 2.0), (2.0, 3.0)][..]));
    /// ```
    pub fn with_points(mut self, points: impl IntoIterator<Item = (f64, f64)>) -> Self {
        self.points = points.into_iter().collect();
        self
    }

    fn finite(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.points
            .iter()
            .copied()
            .filter(|(x, y)| x.is_finite() && y.is_finite())
    }
}

/// A line or scatter chart: one or more [`Series`] with a y axis, x axis
/// labels and a legend.
///
/// - [`Charset::Braille`] (the default) plots 2×4 dots per cell.
///   [`Charset::Blocks`] and [`Charset::Ascii`] plot at cell resolution,
///   each series with its own marker (`●◆▲■○`, or `*`, `+`, `o`, `x`, `.`),
///   lines drawn as a run of markers.
/// - Series are told apart by colour (`chart.series.1` to `.5`) **and** by
///   marker: the legend shows each series' marker in its colour. Braille
///   dots carry no shape, so when the console shows no colour and there is
///   more than one series, the chart plots at cell resolution with markers
///   instead.
/// - Every row and column of the plot stands for one exact value, at its
///   centre. Axis labels sit on evenly spaced rows and columns, and each
///   names the value of the row or column it is on. The scales round out to
///   a step that fits whole rows and columns (2, 5, 10, 25… a label apart),
///   unless you fix them with [`y_range`](Self::y_range) and
///   [`x_range`](Self::x_range); then only rows whose value the format
///   writes exactly are labelled (at least the two bounds).
/// - It is [`height`](Self::height) rows of plot (6 to 10 by default, the
///   one the labels fit best) plus an axis line, a row of x labels and the
///   legend. It fills the width it is
///   given (or [`width`](Self::width)); when that is short it drops the y
///   labels, then the axes, and the x labels and legend are cut to fit.
///
/// ```
/// use rich::Console;
/// use rich_ext::chart::{Charset, LineChart, Series};
///
/// let console = Console::builder().width(24).color_system(None).build();
/// let chart = LineChart::new()
///     .series(Series::from_values("load", [1.0, 3.0, 2.0, 5.0, 4.0]))
///     .height(6)
///     .charset(Charset::Ascii);
/// assert_eq!(
///     console.render_export(&chart),
///     concat!(
///         "6 +                     \n",
///         "5 +               ***   \n",
///         "4 +             **   ***\n",
///         "3 +    ****   **        \n",
///         "2 +  **    ***          \n",
///         "1 +**                   \n",
///         "  ++----+----+----+----+\n",
///         "   0    1    2    3    4\n",
///         "* load                  \n",
///     )
/// );
/// ```
#[derive(Clone, Debug, PartialEq)]
#[must_use = "builder methods return a new value; it does nothing until it is rendered or used"]
pub struct LineChart {
    series: Vec<Series>,
    height: Option<usize>,
    width: Option<usize>,
    x_min: Option<f64>,
    x_max: Option<f64>,
    y_min: Option<f64>,
    y_max: Option<f64>,
    charset: Charset,
    legend: bool,
    y_format: ValueFormat,
    x_format: ValueFormat,
}

impl Default for LineChart {
    fn default() -> Self {
        Self::new()
    }
}

impl LineChart {
    /// An empty chart; add series with [`series`](Self::series).
    pub fn new() -> Self {
        LineChart {
            series: Vec::new(),
            height: None,
            width: None,
            x_min: None,
            x_max: None,
            y_min: None,
            y_max: None,
            charset: Charset::Auto,
            legend: true,
            y_format: ValueFormat::Compact,
            x_format: ValueFormat::Compact,
        }
    }

    /// Add a series.
    pub fn series(mut self, series: Series) -> Self {
        self.series.push(series);
        self
    }

    /// The series, in legend order.
    pub fn all_series(&self) -> &[Series] {
        &self.series
    }

    /// Rows of plot, not counting the axis, x labels and legend (at least
    /// 1, at most 65535). By default the chart takes 6 to 10 rows, near 8, picking the
    /// height whose rows its y labels divide evenly.
    pub fn height(mut self, rows: usize) -> Self {
        self.height = Some(rows.clamp(1, MAX_HEIGHT));
        self
    }

    /// Width in cells (default: the width it is given).
    pub fn width(mut self, width: usize) -> Self {
        self.width = Some(width.max(1));
        self
    }

    /// Fix the x scale; points outside are clamped to its edges.
    pub fn x_range(mut self, min: f64, max: f64) -> Self {
        self.x_min = Some(min);
        self.x_max = Some(max);
        self
    }

    /// Fix the y scale; points outside are clamped to its edges.
    pub fn y_range(mut self, min: f64, max: f64) -> Self {
        self.y_min = Some(min);
        self.y_max = Some(max);
        self
    }

    /// Glyphs to draw with (default [`Charset::Auto`]: Braille).
    pub fn charset(mut self, charset: Charset) -> Self {
        self.charset = charset;
        self
    }

    /// Show the legend (default on, when any series has a name).
    pub fn legend(mut self, show: bool) -> Self {
        self.legend = show;
        self
    }

    /// How the y axis writes values (default [`ValueFormat::Compact`]).
    pub fn y_format(mut self, format: ValueFormat) -> Self {
        self.y_format = format;
        self
    }

    /// How the x axis writes values (default [`ValueFormat::Compact`]).
    pub fn x_format(mut self, format: ValueFormat) -> Self {
        self.x_format = format;
        self
    }

    /// The y labels' width in a chart `width` wide, and whether the labels
    /// and the axis line are drawn.
    fn label_room(y_axis: &AxisFit, width: usize) -> (usize, bool, bool) {
        let label_w = y_axis
            .labels
            .iter()
            .map(|(_, l)| cells(l))
            .max()
            .unwrap_or(0);
        let (labels, axis) = if label_w > 0 && width >= label_w + 2 + MIN_PLOT {
            (true, true)
        } else if width >= 2 {
            (false, true)
        } else {
            (false, false)
        };
        (label_w, labels, axis)
    }

    /// Where the plot is in the chart drawn `width` cells wide (or its
    /// [`width`](Self::width)): the cells before its first column (the y
    /// labels and axis), and the x value each of its columns stands for,
    /// left to right; `None` with no data. Its rows are the chart's first
    /// lines. What a cursor over the chart needs.
    ///
    /// ```
    /// use rich_ext::chart::{LineChart, Series};
    ///
    /// let chart = LineChart::new()
    ///     .series(Series::from_values("load", [1.0, 3.0, 2.0, 5.0, 4.0]))
    ///     .height(6);
    /// let (left, xs) = chart.plot_columns(24).unwrap();
    /// // `6 +`: a label, a space and the axis.
    /// assert_eq!(left, 3);
    /// assert_eq!((xs[0], xs[xs.len() - 1]), (0.0, 4.0));
    /// ```
    pub fn plot_columns(&self, width: usize) -> Option<(usize, Vec<f64>)> {
        let width = self.width.map_or(width, |w| w.min(width));
        if self.series.iter().all(|s| s.finite().next().is_none()) {
            return None;
        }
        let y_axis = self.y_axis();
        let (label_w, labels, axis) = Self::label_room(&y_axis, width);
        let prefix = if labels { label_w + 1 } else { 0 } + usize::from(axis);
        let plot_w = width.saturating_sub(prefix).max(1);
        let x_axis = self.x_axis(plot_w);
        let xs = (0..plot_w)
            .map(|column| super::scale::along(x_axis.lo, column as f64, x_axis.unit))
            .collect();
        Some((prefix, xs))
    }

    /// The y axis: how many rows, what each is worth, and its labels.
    fn y_axis(&self) -> AxisFit {
        let ys = self.series.iter().flat_map(|s| s.finite().map(|p| p.1));
        let fixed = self.y_min.is_some() || self.y_max.is_some();
        let data = Scale::from_values(ys).bounds(self.y_min, self.y_max);
        let (cells, wanted): (Vec<usize>, usize) = match self.height {
            Some(rows) => (vec![rows - 1], (rows / 2 + 1).clamp(2, 6)),
            None => (vec![7, 6, 8, 5, 9], 5),
        };
        axis::fit(&AxisRequest {
            data,
            fixed,
            cells: &cells,
            wanted,
            label_room: false,
            format: self.y_format,
        })
    }

    /// The x axis across `columns` columns.
    fn x_axis(&self, columns: usize) -> AxisFit {
        let xs = self.series.iter().flat_map(|s| s.finite().map(|p| p.0));
        let fixed = self.x_min.is_some() || self.x_max.is_some();
        let data = Scale::from_values(xs).bounds(self.x_min, self.x_max);
        let guess =
            cells(&self.x_format.format(data.min())).max(cells(&self.x_format.format(data.max())));
        axis::fit(&AxisRequest {
            data,
            fixed,
            cells: &[columns.saturating_sub(1)],
            wanted: (columns / (guess + 3)).max(2),
            label_room: true,
            format: self.x_format,
        })
    }

    fn marker(&self, index: usize, ascii: bool) -> char {
        let set = if ascii {
            &ASCII_MARKERS
        } else {
            &UNICODE_MARKERS
        };
        self.series[index]
            .marker
            .filter(|m| char_cell_width(*m) == 1 && (!ascii || m.is_ascii()))
            .unwrap_or(set[index % set.len()])
    }

    fn series_style(&self, console: &Console, index: usize) -> Style {
        match &self.series[index].style {
            Some(spec) => user_style(console, spec),
            None => theme_style(console, &series_key(index)),
        }
    }

    fn lines(&self, console: &Console, options: &ConsoleOptions) -> Vec<Line> {
        let width = self
            .width
            .map_or(options.max_width, |w| w.min(options.max_width));
        let mut charset = self.charset.resolve(console, options, Charset::Braille);
        let colour = has_colour(console);
        if charset == Charset::Braille && !colour && self.series.len() > 1 {
            charset = Charset::Blocks;
        }
        let ascii = charset == Charset::Ascii;
        if self.series.iter().all(|s| s.finite().next().is_none()) {
            let mut line = Line::new();
            line.push(&truncate("no data", width, ascii), None);
            return vec![line];
        }
        let y_axis = self.y_axis();
        let rows = y_axis.cells + 1;
        let axis_style = colour.then(|| theme_style(console, "chart.axis"));
        let label_style = colour.then(|| theme_style(console, "chart.label"));

        // Y labels and the space they need.
        let (label_w, labels, axis) = Self::label_room(&y_axis, width);
        let prefix = if labels { label_w + 1 } else { 0 } + usize::from(axis);
        let plot_w = width.saturating_sub(prefix).max(1);
        let x_axis = self.x_axis(plot_w);

        // Plot. Each row and column has an exact value at its centre; in
        // Braille that centre falls between its middle dots.
        let braille = charset == Charset::Braille;
        let (dot_w, dot_h) = if braille {
            (plot_w * 2, rows * 4)
        } else {
            (plot_w, rows)
        };
        let to_dot = |x: f64, y: f64| -> (i64, i64) {
            let col = x_axis.position(x);
            let row = y_axis.cells as f64 - y_axis.position(y);
            let (dx, dy) = if braille {
                (col * 2.0 + 0.5, row * 4.0 + 1.5)
            } else {
                (col, row)
            };
            (
                (dx.round() as i64).clamp(0, dot_w as i64 - 1),
                (dy.round() as i64).clamp(0, dot_h as i64 - 1),
            )
        };
        let mut canvas = DotCanvas::new(plot_w, rows);
        let mut grid: Vec<Option<(char, usize)>> = vec![None; plot_w * rows];
        for (index, series) in self.series.iter().enumerate() {
            let marker = self.marker(index, ascii);
            let mut plot = |(x, y): (i64, i64)| {
                if braille {
                    canvas.set(x, y, index);
                } else if x >= 0 && y >= 0 && (x as usize) < plot_w && (y as usize) < rows {
                    grid[y as usize * plot_w + x as usize] = Some((marker, index));
                }
            };
            let mut previous: Option<(i64, i64)> = None;
            for &(x, y) in &series.points {
                if !(x.is_finite() && y.is_finite()) {
                    previous = None;
                    continue;
                }
                let point = to_dot(x, y);
                match (series.kind, previous) {
                    (SeriesKind::Line, Some(from)) => {
                        for p in bresenham(from, point) {
                            plot(p);
                        }
                    }
                    _ => plot(point),
                }
                previous = Some(point);
            }
        }

        // The row each y label names, counted from the top.
        let mut tick_rows: Vec<Option<&str>> = vec![None; rows];
        for (position, label) in &y_axis.labels {
            tick_rows[y_axis.cells - position] = Some(label.as_str());
        }

        let styles: Vec<Option<Style>> = (0..self.series.len())
            .map(|i| colour.then(|| self.series_style(console, i)))
            .collect();
        let (v_axis, v_tick, corner, h_axis, h_tick) = if ascii {
            ('|', '+', '+', '-', '+')
        } else {
            ('│', '┤', '└', '─', '┬')
        };
        let mut out = Vec::new();
        for (row, tick) in tick_rows.iter().enumerate() {
            let mut line = Line::new();
            if labels {
                let label = tick.unwrap_or("");
                line.pad(label_w - cells(label));
                line.push(label, label_style.clone());
                line.pad(1);
            }
            if axis {
                let glyph = if tick.is_some() { v_tick } else { v_axis };
                line.push(&glyph.to_string(), axis_style.clone());
            }
            for col in 0..plot_w {
                let (glyph, layer) = if braille {
                    if canvas.is_set(col, row) {
                        let (c, layer) = canvas.cell(col, row);
                        (c, layer)
                    } else {
                        (' ', None)
                    }
                } else {
                    match grid[row * plot_w + col] {
                        Some((c, layer)) => (c, Some(layer)),
                        None => (' ', None),
                    }
                };
                let style = layer.and_then(|l| styles[l].clone());
                line.push(&glyph.to_string(), style);
            }
            out.push(line);
        }

        // X axis and labels.
        if axis {
            // Labels on evenly spaced columns, each the column's value.
            let x_ticks: Vec<(usize, String)> = x_axis
                .labels
                .iter()
                .filter(|(col, _)| *col < plot_w)
                .cloned()
                .collect();
            let mut rule = Line::new();
            rule.pad(prefix - 1);
            let mut glyphs: Vec<char> = vec![h_axis; plot_w];
            for (col, _) in &x_ticks {
                glyphs[*col] = h_tick;
            }
            rule.push(&corner.to_string(), axis_style.clone());
            rule.push(&glyphs.into_iter().collect::<String>(), axis_style.clone());
            out.push(rule);

            let mut row = vec![' '; plot_w];
            let mut free_from = 0usize;
            for (col, label) in &x_ticks {
                let len = label.chars().count();
                if len > plot_w {
                    continue;
                }
                let start = col.saturating_sub(len / 2).min(plot_w - len);
                if start < free_from {
                    continue;
                }
                for (i, c) in label.chars().enumerate() {
                    row[start + i] = c;
                }
                free_from = start + len + 1;
            }
            let mut labels_line = Line::new();
            labels_line.pad(prefix);
            labels_line.push(&row.into_iter().collect::<String>(), label_style.clone());
            out.push(labels_line);
        }

        // Legend: marker and name, in series order, wrapped to the width.
        if self.legend && self.series.iter().any(|s| !s.name.is_empty()) {
            let mut line = Line::new();
            for (index, series) in self.series.iter().enumerate() {
                let name = truncate(&series.name, width.saturating_sub(2), ascii);
                let entry_w = 2 + cells(&name);
                if line.width() > 0 && line.width() + 2 + entry_w > width {
                    out.push(std::mem::take(&mut line));
                }
                if line.width() > 0 {
                    line.pad(2);
                }
                line.push(
                    &self.marker(index, ascii).to_string(),
                    styles[index].clone(),
                );
                line.pad(1);
                line.push(&name, label_style.clone());
            }
            out.push(line);
        }
        out
    }
}

/// `Line chart, 2 series, x from 0 to 23, y from 12 to 52`, then a line
/// per series: its name and kind, then its facts (`24 points, min 12, max
/// 52, last 14, trend up`). The ranges are the fixed ones, else the data's.
impl crate::a11y::AccessibleText for LineChart {
    fn accessible_text(&self, _width: usize) -> String {
        use super::describe::{counted, extent, range, series};
        let lines = self
            .series
            .iter()
            .filter(|s| s.kind == SeriesKind::Line)
            .count();
        let what = match (lines, self.series.len() - lines) {
            (_, 0) => "Line chart",
            (0, _) => "Scatter chart",
            _ => "Line and scatter chart",
        };
        if self.series.is_empty() {
            return format!("{what}, no series");
        }
        let mut head = format!("{what}, {}", counted(self.series.len(), "series", "series"));
        let finite = || self.series.iter().flat_map(|s| s.finite());
        let axis = |fixed: (Option<f64>, Option<f64>), data: Option<(f64, f64)>, format| {
            let lo = fixed.0.or(data.map(|d| d.0))?;
            let hi = fixed.1.or(data.map(|d| d.1))?;
            Some(range(lo.min(hi), lo.max(hi), format))
        };
        if let Some(x) = axis(
            (self.x_min, self.x_max),
            extent(finite().map(|p| p.0)),
            self.x_format,
        ) {
            head.push_str(&format!(", x {x}"));
        }
        if let Some(y) = axis(
            (self.y_min, self.y_max),
            extent(finite().map(|p| p.1)),
            self.y_format,
        ) {
            head.push_str(&format!(", y {y}"));
        }
        let mut out = vec![head];
        for (index, s) in self.series.iter().enumerate() {
            let name = if s.name.is_empty() {
                format!("series {}", index + 1)
            } else {
                s.name.clone()
            };
            let kind = match s.kind {
                SeriesKind::Line => "line",
                SeriesKind::Scatter => "points",
            };
            let facts = series(&s.points, self.y_format, ("point", "points"));
            out.push(format!("{name}, {kind}: {facts}"));
        }
        out.join("\n")
    }
}

impl LineChart {
    /// The finite y values' range, or the fixed one: what a shared scale
    /// unifies.
    pub(crate) fn y_extent(&self) -> Option<(f64, f64)> {
        let data =
            super::describe::extent(self.series.iter().flat_map(|s| s.finite().map(|p| p.1)));
        let lo = self.y_min.or(data.map(|d| d.0))?;
        let hi = self.y_max.or(data.map(|d| d.1))?;
        Some((lo.min(hi), lo.max(hi)))
    }

    /// Whether it shows a legend.
    pub(crate) fn has_legend(&self) -> bool {
        self.legend && self.series.iter().any(|s| !s.name.is_empty())
    }

    /// Series `index`'s marker and style, for a legend drawn elsewhere.
    pub(crate) fn legend_entry(
        &self,
        console: &Console,
        options: &ConsoleOptions,
        index: usize,
    ) -> (char, Option<Style>) {
        let ascii = self.charset.resolve(console, options, Charset::Braille) == Charset::Ascii;
        (
            self.marker(index, ascii),
            has_colour(console).then(|| self.series_style(console, index)),
        )
    }
}

impl crate::surface::Draw for LineChart {
    fn draw(
        &self,
        console: &Console,
        options: &ConsoleOptions,
        screen: &mut crate::surface::Screen,
        rect: crate::surface::Rect,
    ) {
        super::draw_lines(
            self.lines(console, options),
            options.max_width,
            options,
            screen,
            rect,
        );
    }
}

impl Renderable for LineChart {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        lines_to_segments(self.lines(console, options), options.max_width)
    }

    fn measure(&self, _console: &Console, options: &ConsoleOptions) -> Measurement {
        let max = self.width.unwrap_or(options.max_width);
        Measurement::new(max.min(12), max)
            .with_maximum(options.max_width)
            .normalize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::AccessibleText;

    #[test]
    fn accessible_text_reads_each_series() {
        let chart = LineChart::new()
            .series(Series::from_values("api", [1.0, 3.0, 2.0, 5.0]))
            .series(Series::scatter("p99", [(0.0, 9.0), (3.0, 7.0)]));
        assert_eq!(
            chart.accessible_text(80),
            "Line and scatter chart, 2 series, x from 0 to 3, y from 1 to 9\n\
             api, line: 4 points, min 1, max 5, last 5, trend up\n\
             p99, points: 2 points, min 7, max 9, last 7, trend down"
        );
        // A fixed range is the axis's; a series without a name is numbered.
        let fixed = LineChart::new()
            .series(Series::from_values("", [4.0, 4.0, f64::NAN]))
            .y_range(0.0, 10.0);
        assert_eq!(
            fixed.accessible_text(80),
            "Line chart, 1 series, x from 0 to 1, y from 0 to 10\n\
             series 1, line: 3 points, 1 missing, min 4, max 4, last 4, trend flat"
        );
        assert_eq!(
            LineChart::new().accessible_text(80),
            "Line chart, no series"
        );
    }
}
