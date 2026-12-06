//! What the terminal shows at one moment, resolved to colours.

use std::sync::Arc;

use rich::terminal_theme::TerminalTheme;
use rich::{Color, Segment, Style};
use rich_ext::frame::Frame;

use crate::emulator::{Screen, ScreenColor};
use crate::graphics::Tile;

/// An RGB colour.
pub type Rgb = (u8, u8, u8);

/// The palette a recording is drawn in: rich's [`TerminalTheme`], as
/// plain RGB (the two convert both ways).
///
/// ```
/// use rich_record::Theme;
///
/// let theme = Theme::default();
/// let rich = rich::terminal_theme::TerminalTheme::from(&theme);
/// assert_eq!(Theme::from(&rich), theme);
/// assert_eq!(theme.indexed(196), (255, 0, 0));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Theme {
    /// The default background.
    pub background: Rgb,
    /// The default foreground.
    pub foreground: Rgb,
    /// The 16 ANSI colours: 0–7, then their bright forms.
    pub ansi: [Rgb; 16],
}

impl Default for Theme {
    /// rich's SVG export theme (`terminal_theme::SVG_EXPORT_THEME`), so
    /// recordings match the docs' other screenshots.
    fn default() -> Self {
        Theme::from(&rich::terminal_theme::SVG_EXPORT_THEME)
    }
}

impl From<&TerminalTheme> for Theme {
    fn from(theme: &TerminalTheme) -> Theme {
        let rgb = |c: rich::ColorTriplet| (c.red, c.green, c.blue);
        Theme {
            background: rgb(theme.background),
            foreground: rgb(theme.foreground),
            ansi: theme.ansi.map(rgb),
        }
    }
}

impl From<TerminalTheme> for Theme {
    fn from(theme: TerminalTheme) -> Theme {
        Theme::from(&theme)
    }
}

impl From<&Theme> for TerminalTheme {
    fn from(theme: &Theme) -> TerminalTheme {
        theme.terminal_theme()
    }
}

impl From<Theme> for TerminalTheme {
    fn from(theme: Theme) -> TerminalTheme {
        theme.terminal_theme()
    }
}

impl Theme {
    /// The theme as rich's exporters take it.
    pub(crate) fn terminal_theme(&self) -> TerminalTheme {
        let triplet = |(r, g, b): Rgb| rich::ColorTriplet::new(r, g, b);
        TerminalTheme {
            background: triplet(self.background),
            foreground: triplet(self.foreground),
            ansi: self.ansi.map(triplet),
        }
    }

    /// A colour from the xterm 256-colour palette: the theme's 16, the
    /// 6×6×6 cube, then the grey ramp.
    pub fn indexed(&self, index: u8) -> Rgb {
        match index {
            0..=15 => self.ansi[index as usize],
            16..=231 => {
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                let n = index - 16;
                (level(n / 36), level(n / 6 % 6), level(n % 6))
            }
            _ => {
                let grey = 8 + (index - 232) * 10;
                (grey, grey, grey)
            }
        }
    }

    /// A screen colour in this theme: `default` for the default, and the
    /// eight standard colours turned bright when `brighten` (bold text).
    pub fn resolve(&self, colour: ScreenColor, default: Rgb, brighten: bool) -> Rgb {
        match colour {
            ScreenColor::Indexed(index) if brighten && index < 8 => self.ansi[index as usize + 8],
            ScreenColor::Indexed(index) => self.indexed(index),
            ScreenColor::Rgb(r, g, b) => (r, g, b),
            _ => default,
        }
    }
}

/// One terminal cell, resolved to colours. A wide character is followed by a
/// continuation cell with empty text and width 0. Dim and reverse video are
/// folded into the colours; strikethrough and blink are not kept.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Cell {
    /// The cell's text: a character or a cluster, empty for a continuation.
    pub text: String,
    /// Its width in columns: 1, 2, or 0 for a continuation.
    pub width: u8,
    /// The foreground colour.
    pub fg: Rgb,
    /// The background colour.
    pub bg: Rgb,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Underlined.
    pub underline: bool,
}

impl Cell {
    /// A cell showing `text`, `width` columns wide, in these colours, with
    /// no attributes.
    pub fn new(text: impl Into<String>, width: u8, fg: Rgb, bg: Rgb) -> Cell {
        Cell {
            text: text.into(),
            width,
            fg,
            bg,
            bold: false,
            italic: false,
            underline: false,
        }
    }

    fn blank(theme: &Theme) -> Cell {
        Cell {
            text: " ".into(),
            width: 1,
            fg: theme.foreground,
            bg: theme.background,
            bold: false,
            italic: false,
            underline: false,
        }
    }

    /// Whether this is the second cell of a wide character.
    pub fn is_continuation(&self) -> bool {
        self.width == 0
    }

    /// Whether two cells differ only in text: runs of such cells are drawn
    /// as one.
    pub fn same_style(&self, other: &Cell) -> bool {
        (self.fg, self.bg, self.bold, self.italic, self.underline)
            == (
                other.fg,
                other.bg,
                other.bold,
                other.italic,
                other.underline,
            )
    }
}

/// The screen: rows of cells, the cursor, when it is shown, and the images
/// drawn over the cells.
///
/// ```
/// use rich_record::{Snapshot, Theme};
/// use rich_record::terminal::Terminal;
///
/// let mut terminal = Terminal::new(2, 10);
/// terminal.process(b"\x1b[1;31mhi\x1b[0m")?;
/// let snapshot = terminal.snapshot(&Theme::default());
/// assert_eq!(snapshot.text_grid(), "hi\n\n");
/// assert!(snapshot.rows[0][0].bold);
/// // Bold red is drawn bright red, as most terminals do.
/// assert_eq!(snapshot.rows[0][0].fg, Theme::default().ansi[9]);
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Snapshot {
    /// The rows, top to bottom.
    pub rows: Vec<Vec<Cell>>,
    /// The cursor (column, row) when it is shown.
    pub cursor: Option<(u16, u16)>,
    /// Images the program drew (Kitty, Sixel, iTerm2), in the order they
    /// are drawn: PNG, GIF, APNG and video frames show them; text grids
    /// and SVGs show the cells under them. Empty from
    /// [`Snapshot::from_frame`].
    pub images: Vec<Tile>,
}

impl Snapshot {
    /// A snapshot of these rows (each as wide as the first), with no
    /// cursor and no images.
    pub fn new(rows: Vec<Vec<Cell>>) -> Snapshot {
        Snapshot {
            rows,
            cursor: None,
            images: Vec::new(),
        }
    }

    /// Read `screen` through `theme`. Reverse video swaps the colours; bold
    /// turns the eight standard foreground colours bright, as most
    /// terminals do; dim blends the foreground halfway to the background.
    /// A cluster's cell is followed by continuations (width 0) up to its
    /// width. The images are [`Terminal::snapshot`]'s to add.
    ///
    /// [`Terminal::snapshot`]: crate::emulator::Terminal::snapshot
    pub(crate) fn read(screen: &Screen<'_>, theme: &Theme) -> Snapshot {
        let (height, _) = screen.size();
        let mut rows = Vec::with_capacity(usize::from(height));
        for y in 0..height {
            let row = screen
                .row(y)
                .into_iter()
                .map(|cell| {
                    let bold = cell.bold();
                    let mut fg = theme.resolve(cell.fg(), theme.foreground, bold);
                    let mut bg = theme.resolve(cell.bg(), theme.background, false);
                    if cell.inverse() {
                        std::mem::swap(&mut fg, &mut bg);
                    }
                    if cell.dim() {
                        fg = (
                            ((fg.0 as u16 + bg.0 as u16) / 2) as u8,
                            ((fg.1 as u16 + bg.1 as u16) / 2) as u8,
                            ((fg.2 as u16 + bg.2 as u16) / 2) as u8,
                        );
                    }
                    Cell {
                        text: cell.text().to_string(),
                        width: cell.width(),
                        fg,
                        bg,
                        bold,
                        italic: cell.italic(),
                        underline: cell.underline(),
                    }
                })
                .collect();
            rows.push(row);
        }
        let cursor = screen.cursor();
        Snapshot {
            rows,
            cursor: cursor.visible.then_some((cursor.column, cursor.row)),
            images: Vec::new(),
        }
    }

    /// Rendered output as a screen `columns` wide, without a terminal: each
    /// cell of `frame` resolved through `theme` as rich's SVG export does
    /// (reverse swaps the colours, dim blends the foreground 40% towards the
    /// background; bold keeps its colour). Shorter rows are padded with
    /// blanks and longer ones cropped, a wide character that would straddle
    /// the edge becoming a blank. There is no cursor, and always at least
    /// one row.
    pub fn from_frame(frame: &Frame, theme: &Theme, columns: usize) -> Snapshot {
        let terminal = theme.terminal_theme();
        let rgb = |c: rich::ColorTriplet| (c.red, c.green, c.blue);
        let mut rows = Vec::with_capacity(frame.height().max(1));
        for y in 0..frame.height() {
            let mut row: Vec<Cell> = Vec::with_capacity(columns);
            let mut cropped = false;
            for cell in frame.cells(y) {
                if row.len() >= columns {
                    break;
                }
                if cell.is_continuation() {
                    if cropped {
                        continue;
                    }
                    let lead = row.last().cloned().unwrap_or_else(|| Cell::blank(theme));
                    row.push(Cell {
                        text: String::new(),
                        width: 0,
                        ..lead
                    });
                    continue;
                }
                cropped = row.len() + usize::from(cell.width) > columns;
                if cropped {
                    row.push(Cell::blank(theme));
                    continue;
                }
                let style = frame.styles().get(cell.style);
                let mut fg = style
                    .and_then(Style::color)
                    .map_or(terminal.foreground, |c| terminal.resolve(c, true));
                let mut bg = style
                    .and_then(Style::bgcolor)
                    .map_or(terminal.background, |c| terminal.resolve(c, false));
                let attr = |index: usize| style.and_then(|s| s.attr(index)) == Some(true);
                if attr(6) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if attr(1) {
                    fg = rich::terminal_theme::blend_rgb(fg, bg, 0.4);
                }
                row.push(Cell {
                    text: cell.text.to_string(),
                    width: cell.width,
                    fg: rgb(fg),
                    bg: rgb(bg),
                    bold: attr(0),
                    italic: attr(2),
                    underline: attr(3) || attr(4),
                });
            }
            while row.len() < columns {
                row.push(Cell::blank(theme));
            }
            rows.push(row);
        }
        if rows.is_empty() {
            rows.push(vec![Cell::blank(theme); columns]);
        }
        Snapshot {
            rows,
            cursor: None,
            images: Vec::new(),
        }
    }

    /// The width in columns.
    pub fn columns(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    /// The screen as rich segments, one run per stretch of equal style and
    /// a line break between rows: what [`Snapshot::to_frame`] builds on.
    pub fn to_segments(&self) -> Vec<Segment> {
        let mut segments = Vec::new();
        for (y, row) in self.rows.iter().enumerate() {
            if y > 0 {
                segments.push(Segment::line());
            }
            let mut run = String::new();
            let mut style: Option<&Cell> = None;
            for cell in row.iter().filter(|cell| !cell.is_continuation()) {
                if style.is_some_and(|s| !s.same_style(cell)) {
                    segments.push(Segment::new(
                        std::mem::take(&mut run),
                        style.map(rich_style),
                    ));
                }
                style = Some(cell);
                run.push_str(&cell.text);
            }
            if let Some(style) = style {
                segments.push(Segment::new(run, Some(rich_style(style))));
            }
        }
        segments
    }

    /// The screen as a [`Frame`], for cell diffs, snapshots and the text
    /// grid.
    pub fn to_frame(&self) -> Frame {
        Frame::from_segments(&self.to_segments())
    }

    /// The screen as a [`Frame`] for rich-ext's exporters: the theme's own
    /// foreground and background are left unset, so an export draws them as
    /// its theme's defaults (no background rectangle behind every cell).
    pub fn export_frame(&self, theme: &Theme) -> Frame {
        Frame::from_segments(&self.export_segments(theme))
    }

    fn export_segments(&self, theme: &Theme) -> Vec<Segment> {
        let mut segments = Vec::new();
        for (y, row) in self.rows.iter().enumerate() {
            if y > 0 {
                segments.push(Segment::line());
            }
            let mut run = String::new();
            let mut style: Option<&Cell> = None;
            for cell in row.iter().filter(|cell| !cell.is_continuation()) {
                if style.is_some_and(|s| !s.same_style(cell)) {
                    let done = style.map(|cell| export_style(cell, theme));
                    segments.push(Segment::new(std::mem::take(&mut run), done));
                }
                style = Some(cell);
                run.push_str(&cell.text);
                // The exporters place text by rich's cell widths, the grid by
                // the emulator's; they disagree on some characters (skin-tone
                // modifiers, Indic marks). Pad a cell rich measures narrower,
                // so every column after it lands where the grid has it.
                let measured = rich::cells::cell_len(&cell.text);
                for _ in measured..usize::from(cell.width) {
                    run.push(' ');
                }
            }
            if let Some(style) = style {
                segments.push(Segment::new(run, Some(export_style(style, theme))));
            }
        }
        segments
    }

    /// The text of every row, trailing spaces removed: what `--check`
    /// compares.
    pub fn text_grid(&self) -> String {
        let frame = self.to_frame();
        let mut out = String::new();
        for line in frame.plain().split('\n') {
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

/// One cell, packed: its text (a character, or an index into its row's
/// longer texts), width, colours and attributes, in 12 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PackedCell {
    /// A character, or [`LONG_TEXT`] plus an index into the row's texts.
    text: u32,
    width: u8,
    fg: Rgb,
    bg: Rgb,
    /// Bold 1, italic 2, underline 4.
    attributes: u8,
}

/// Marks a [`PackedCell`] text that is an index, not a character.
const LONG_TEXT: u32 = 1 << 31;

/// A row of packed cells and the texts longer than a character in it.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct PackedRow {
    cells: Vec<PackedCell>,
    texts: Vec<String>,
}

impl PackedRow {
    fn pack(row: &[Cell]) -> PackedRow {
        let mut texts = Vec::new();
        let cells = row
            .iter()
            .map(|cell| {
                let mut chars = cell.text.chars();
                let text = match (chars.next(), chars.next()) {
                    (Some(c), None) => c as u32,
                    (None, _) => LONG_TEXT | u32::MAX >> 1,
                    _ => {
                        texts.push(cell.text.clone());
                        LONG_TEXT | (texts.len() as u32 - 1)
                    }
                };
                PackedCell {
                    text,
                    width: cell.width,
                    fg: cell.fg,
                    bg: cell.bg,
                    attributes: u8::from(cell.bold)
                        | u8::from(cell.italic) << 1
                        | u8::from(cell.underline) << 2,
                }
            })
            .collect();
        PackedRow { cells, texts }
    }

    /// The row's cells.
    pub(crate) fn cells(&self) -> Vec<Cell> {
        self.cells
            .iter()
            .map(|cell| Cell {
                text: if cell.text & LONG_TEXT == 0 {
                    char::from_u32(cell.text).map_or_else(String::new, String::from)
                } else {
                    self.texts
                        .get((cell.text & !LONG_TEXT) as usize)
                        .cloned()
                        .unwrap_or_default()
                },
                width: cell.width,
                fg: cell.fg,
                bg: cell.bg,
                bold: cell.attributes & 1 != 0,
                italic: cell.attributes & 2 != 0,
                underline: cell.attributes & 4 != 0,
            })
            .collect()
    }
}

/// A [`Snapshot`] packed for a [`Timeline`](crate::pty::Timeline),
/// which keeps one for every frame: about 12 bytes a cell, and each row
/// equal to the frame before's shared with it, so a recording of 35 frames
/// a second costs megabytes, not gigabytes. [`Packed::snapshot`] unpacks
/// it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Packed {
    rows: Vec<Arc<PackedRow>>,
    cursor: Option<(u16, u16)>,
    images: Vec<Tile>,
}

impl Packed {
    /// Pack `snapshot`, sharing the rows it has in common with `before`
    /// (the frame before it), row for row.
    pub(crate) fn pack(snapshot: &Snapshot, before: Option<&Packed>) -> Packed {
        let rows = snapshot
            .rows
            .iter()
            .enumerate()
            .map(|(y, row)| {
                let row = PackedRow::pack(row);
                match before.and_then(|b| b.rows.get(y)) {
                    Some(old) if **old == row => old.clone(),
                    _ => Arc::new(row),
                }
            })
            .collect();
        Packed {
            rows,
            cursor: snapshot.cursor,
            images: snapshot.images.clone(),
        }
    }

    /// The snapshot again.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            rows: self.rows.iter().map(|row| row.cells()).collect(),
            cursor: self.cursor,
            images: self.images.clone(),
        }
    }

    /// Its rows, each shared with the frames that have it too.
    #[cfg(any(test, feature = "record"))]
    pub(crate) fn rows(&self) -> &[Arc<PackedRow>] {
        &self.rows
    }

    /// The width in columns.
    pub fn columns(&self) -> usize {
        self.rows.first().map_or(0, |row| row.cells.len())
    }

    /// The height in rows.
    pub fn height(&self) -> usize {
        self.rows.len()
    }

    /// The cursor (column, row) when it is shown.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        self.cursor
    }

    /// The images drawn over the cells.
    pub fn images(&self) -> &[Tile] {
        &self.images
    }

    /// Whether `other` shows the same cells and images, the cursor aside.
    #[cfg(any(test, feature = "record"))]
    pub(crate) fn same_screen(&self, other: &Packed) -> bool {
        self.images == other.images
            && self.rows.len() == other.rows.len()
            && self
                .rows
                .iter()
                .zip(&other.rows)
                .all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

impl From<&Snapshot> for Packed {
    fn from(snapshot: &Snapshot) -> Packed {
        Packed::pack(snapshot, None)
    }
}

/// [`rich_style`], without the theme's default colours.
fn export_style(cell: &Cell, theme: &Theme) -> Style {
    let mut style = attributes(cell);
    if cell.fg != theme.foreground {
        let (r, g, b) = cell.fg;
        style = style.with_color(Color::from_rgb(r, g, b));
    }
    if cell.bg != theme.background {
        let (r, g, b) = cell.bg;
        style = style.with_bgcolor(Color::from_rgb(r, g, b));
    }
    style
}

fn attributes(cell: &Cell) -> Style {
    let mut attrs = Vec::new();
    if cell.bold {
        attrs.push("bold");
    }
    if cell.italic {
        attrs.push("italic");
    }
    if cell.underline {
        attrs.push("underline");
    }
    if attrs.is_empty() {
        Style::new()
    } else {
        Style::parse(&attrs.join(" ")).expect("known attributes")
    }
}

fn rich_style(cell: &Cell) -> Style {
    let base = attributes(cell);
    let (r, g, b) = cell.fg;
    let (br, bg, bb) = cell.bg;
    base.with_color(Color::from_rgb(r, g, b))
        .with_bgcolor(Color::from_rgb(br, bg, bb))
}

/// The snapshot of a terminal of `rows` x `columns` after `bytes`.
#[cfg(test)]
pub(crate) fn test_snapshot(bytes: &[u8], rows: u16, columns: u16) -> Snapshot {
    let mut terminal = crate::emulator::Terminal::new(rows, columns);
    terminal
        .process(bytes)
        .expect("the emulator takes the bytes");
    terminal.snapshot(&Theme::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(bytes: &[u8], rows: u16, columns: u16) -> Snapshot {
        crate::snapshot::test_snapshot(bytes, rows, columns)
    }

    #[test]
    fn colours_attributes_and_wide_characters() {
        let theme = Theme::default();
        let shot = snapshot(
            "\x1b[1;31mA\x1b[0m\x1b[7mB\x1b[0m漢\x1b[38;2;1;2;3mC".as_bytes(),
            2,
            8,
        );
        let row = &shot.rows[0];
        assert_eq!(row[0].fg, theme.ansi[9], "bold red is bright red");
        assert!(row[0].bold);
        assert_eq!((row[1].fg, row[1].bg), (theme.background, theme.foreground));
        assert_eq!((row[2].text.as_str(), row[2].width), ("漢", 2));
        assert!(row[3].is_continuation());
        assert_eq!(row[4].fg, (1, 2, 3));
    }

    #[test]
    fn text_grid_comes_from_the_frame() {
        let shot = snapshot(b"hello\r\n  world  ", 3, 10);
        assert_eq!(shot.text_grid(), "hello\n  world\n\n");
        assert_eq!(shot.to_frame().height(), 3);
        assert_eq!(shot.cursor, Some((9, 1)));
    }

    #[test]
    fn exports_keep_the_grid_columns_where_rich_measures_differently() {
        // rich gives a skin-tone modifier and a Devanagari vowel sign no
        // width; the emulator gives them cells. The export must still put
        // `XY` in the grid's column, or the SVG draws it (and its red
        // background) cells too far left.
        let theme = Theme::default();
        for line in ["👍🏽ab \x1b[41mXY\x1b[0m|", "नाम ABCDEFGH \x1b[41mXY\x1b[0m|"] {
            let shot = snapshot(line.as_bytes(), 2, 40);
            let grid = shot.rows[0].iter().position(|c| c.text == "X").unwrap();
            let frame = shot.export_frame(&theme);
            let mut column = 0;
            let mut exported = None;
            for run in frame.row(0) {
                let text = frame.run_text(run);
                if let Some(offset) = text.find("XY") {
                    exported = Some(column + rich::cells::cell_len(&text[..offset]));
                    break;
                }
                column += run.cells();
            }
            assert_eq!(exported, Some(grid), "{line:?}");
        }
    }

    #[test]
    fn from_frame_resolves_styles_and_fits_the_width() {
        let theme = Theme::default();
        let segments = [
            Segment::new("ab", Some(Style::parse("bold red").unwrap())),
            Segment::new("c", Some(Style::parse("reverse").unwrap())),
            Segment::new("漢", None),
            Segment::line(),
            Segment::new("0123456789", None),
            Segment::line(),
        ];
        let frame = Frame::from_segments(&segments);
        let shot = Snapshot::from_frame(&frame, &theme, 6);
        assert_eq!(shot.rows.len(), 2);
        assert!(shot.rows.iter().all(|row| row.len() == 6));
        let row = &shot.rows[0];
        // Bold red stays red (theme colour 1), as in rich's SVG.
        assert_eq!((row[0].fg, row[0].bold), (theme.ansi[1], true));
        assert_eq!((row[2].fg, row[2].bg), (theme.background, theme.foreground));
        assert_eq!((row[3].text.as_str(), row[3].width), ("漢", 2));
        assert!(row[4].is_continuation());
        assert_eq!(row[5].text, " ");
        assert_eq!(shot.text_grid(), "abc漢\n012345\n");
        // A wide character that would straddle the edge is dropped.
        let narrow = Snapshot::from_frame(&frame, &theme, 4);
        assert_eq!(narrow.text_grid(), "abc\n0123\n");
        assert_eq!(
            Snapshot::from_frame(&Frame::default(), &theme, 3)
                .rows
                .len(),
            1
        );
    }

    #[test]
    fn packed_snapshots_unpack_and_share_rows() {
        let one = snapshot("ab漢\x1b[1;4;31mx\r\n👩\u{200d}👧 y".as_bytes(), 3, 8);
        let packed = Packed::from(&one);
        assert_eq!(packed.snapshot(), one);
        assert_eq!((packed.columns(), packed.height()), (8, 3));
        // A cell takes 12 bytes, whatever its text.
        assert_eq!(std::mem::size_of::<PackedCell>(), 12);
        // The next frame shares the rows that did not change.
        let two = snapshot("ab漢\x1b[1;4;31mx\r\nchanged".as_bytes(), 3, 8);
        let next = Packed::pack(&two, Some(&packed));
        assert_eq!(next.snapshot(), two);
        assert!(Arc::ptr_eq(&next.rows()[0], &packed.rows()[0]));
        assert!(!Arc::ptr_eq(&next.rows()[1], &packed.rows()[1]));
        assert!(!next.same_screen(&packed));
        let moved = Snapshot {
            cursor: None,
            ..one.clone()
        };
        assert!(Packed::from(&moved).same_screen(&packed));
    }

    #[test]
    fn indexed_palette() {
        let theme = Theme::default();
        assert_eq!(theme.indexed(16), (0, 0, 0));
        assert_eq!(theme.indexed(231), (255, 255, 255));
        assert_eq!(theme.indexed(232), (8, 8, 8));
        assert_eq!(theme.indexed(1), theme.ansi[1]);
    }
}
