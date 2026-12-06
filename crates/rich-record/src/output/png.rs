//! PNG of rendered output, without a tape (#723).
//!
//! The screenshot renderer draws a recorded screen; this draws rendered
//! output instead: a rich-ext [`CellFrame`] or the segments a
//! [`rich::Console`] recorded, resolved through a [`Theme`] as rich's SVG
//! export resolves them. The glyphs are the embedded DejaVu Sans Mono (or
//! [`Fonts::load`]). The same output, width, look and fonts give the same
//! image on every machine running the same version; pixels are not
//! promised across versions.

use std::fmt;

use rich::Segment;
use rich_ext::frame::Frame as CellFrame;

use crate::output::Look;
use crate::output::raster::{self, Canvas, Fonts, MAX_PIXELS};
use crate::snapshot::{Snapshot, Theme};

/// Why no image was drawn.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PngError {
    /// The image would be larger than [`MAX_PIXELS`].
    TooLarge {
        /// The width it would have, in pixels.
        width: usize,
        /// The height it would have, in pixels.
        height: usize,
    },
    /// The text size is not a positive, finite number of pixels.
    InvalidTextSize {
        /// The size given.
        size: f32,
    },
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PngError::TooLarge { width, height } => write!(
                f,
                "a {width}x{height} image is too large to draw (the limit is {MAX_PIXELS} pixels)"
            ),
            PngError::InvalidTextSize { size } => {
                write!(f, "text size {size} is not a positive number")
            }
        }
    }
}

impl std::error::Error for PngError {}

/// `snapshot` drawn as pixels as `look`'s stills are, after checking the
/// text size and [`MAX_PIXELS`].
pub(crate) fn snapshot_canvas(
    snapshot: &Snapshot,
    theme: &Theme,
    fonts: &Fonts,
    look: &Look,
) -> Result<Canvas, PngError> {
    let still = look.still();
    if !(still.size.is_finite() && still.size > 0.0) {
        return Err(PngError::InvalidTextSize { size: still.size });
    }
    let (width, height) = raster::size(snapshot.columns(), snapshot.rows.len(), fonts, &still);
    if width.saturating_mul(height) > MAX_PIXELS {
        return Err(PngError::TooLarge { width, height });
    }
    Ok(raster::render(snapshot, theme, fonts, &still))
}

impl Snapshot {
    /// The screen as a PNG file's bytes, drawn as `look`'s stills are: in
    /// `theme`, with `look`'s window frame, title and caption, at its
    /// [`text_size`](Look::text_size).
    ///
    /// ```
    /// use rich_record::render::{Fonts, Look};
    /// use rich_record::terminal::Terminal;
    /// use rich_record::Theme;
    ///
    /// let mut terminal = Terminal::new(2, 10);
    /// terminal.process(b"hello")?;
    /// let theme = Theme::default();
    /// let snapshot = terminal.snapshot(&theme);
    /// let png = snapshot.to_png(&theme, &Fonts::embedded(), &Look::default().window(false))?;
    /// assert_eq!(&png[1..4], b"PNG");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[cfg_attr(docsrs, doc(cfg(feature = "render")))]
    pub fn to_png(&self, theme: &Theme, fonts: &Fonts, look: &Look) -> Result<Vec<u8>, PngError> {
        snapshot_canvas(self, theme, fonts, look).map(|canvas| canvas.png())
    }
}

/// `frame` as a PNG file's bytes, `columns` wide (default: its widest row;
/// rows are padded to it or cropped), drawn in `theme` as `look`'s stills
/// are.
pub fn frame_png(
    frame: &CellFrame,
    columns: Option<usize>,
    theme: &Theme,
    fonts: &Fonts,
    look: &Look,
) -> Result<Vec<u8>, PngError> {
    let columns = columns.unwrap_or_else(|| frame.width()).max(1);
    let still = look.still();
    if !(still.size.is_finite() && still.size > 0.0) {
        return Err(PngError::InvalidTextSize { size: still.size });
    }
    // Checked before the snapshot is built: a huge width costs nothing.
    let (width, height) = raster::size(columns, frame.height().max(1), fonts, &still);
    if width.saturating_mul(height) > MAX_PIXELS {
        return Err(PngError::TooLarge { width, height });
    }
    Snapshot::from_frame(frame, theme, columns).to_png(theme, fonts, look)
}

/// Recorded segments ([`rich::Console::record_output`]) as a PNG file's
/// bytes: [`frame_png`] of their frame. Control segments are dropped. Pass
/// the console's width as `columns` for an image as wide as the terminal
/// was.
///
/// ```
/// use rich::{Console, Text};
/// use rich_record::render::{segments_png, Fonts, Look};
/// use rich_record::Theme;
///
/// let console = Console::builder().width(20).build();
/// let segments = console.record_output(|c| c.print(&Text::new("hello")));
/// let png = segments_png(&segments, Some(20), &Theme::default(), &Fonts::embedded(), &Look::default())?;
/// assert_eq!(&png[1..4], b"PNG");
/// # Ok::<(), rich_record::render::PngError>(())
/// ```
pub fn segments_png(
    segments: &[Segment],
    columns: Option<usize>,
    theme: &Theme,
    fonts: &Fonts,
    look: &Look,
) -> Result<Vec<u8>, PngError> {
    frame_png(
        &CellFrame::from_segments(segments),
        columns,
        theme,
        fonts,
        look,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich::Style;

    fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = ::png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().expect("a PNG");
        let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut pixels).expect("a frame");
        pixels.truncate(info.buffer_size());
        (info.width, info.height, pixels)
    }

    fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> (u8, u8, u8) {
        let i = ((y * width + x) * 3) as usize;
        (pixels[i], pixels[i + 1], pixels[i + 2])
    }

    #[test]
    fn dimensions_follow_columns_rows_and_size() {
        let fonts = Fonts::embedded();
        let segments = [
            Segment::new("hello", None),
            Segment::line(),
            Segment::new("world", None),
            Segment::line(),
        ];
        let look = Look::default().text_size(16.0).window(false);
        let theme = Theme::default();
        let png = segments_png(&segments, Some(10), &theme, &fonts, &look).unwrap();
        let (width, height, pixels) = decode(&png);
        // 16 px text: cells about 9.6 px wide (DejaVu's advance), lines
        // 21 px, 19 px padding; no title bar.
        assert_eq!(
            (width as usize, height as usize),
            raster::size(10, 2, &fonts, &look.still())
        );
        assert_eq!((width, height), (134, 80));
        // Without a window the corner is the theme's background.
        assert_eq!(pixel(&pixels, width, 0, 0), theme.background);
        // The same input draws the same bytes.
        assert_eq!(
            png,
            segments_png(&segments, Some(10), &theme, &fonts, &look).unwrap()
        );
    }

    #[test]
    fn backgrounds_and_the_window_frame() {
        let fonts = Fonts::embedded();
        let red_bg = Style::parse("on #ff0000").unwrap();
        let segments = [Segment::new("    ", Some(red_bg)), Segment::line()];
        let framed = Look::default().title("demo").text_size(16.0);
        let png = segments_png(&segments, None, &Theme::default(), &fonts, &framed).unwrap();
        let (width, height, pixels) = decode(&png);
        assert_eq!((width, height), (77, 94));
        // The window chrome in the top left; the red cells inside it, at
        // the padding below the title bar.
        assert_eq!(pixel(&pixels, width, 0, 0), (30, 30, 30));
        assert_eq!(pixel(&pixels, width, 22, 60), (255, 0, 0));
    }

    #[test]
    fn refuses_huge_and_bad_sizes() {
        let fonts = Fonts::embedded();
        let frame = CellFrame::from_segments(&[Segment::new("x", None)]);
        let theme = Theme::default();
        let look = Look::default();
        assert!(matches!(
            frame_png(&frame, Some(1_000_000), &theme, &fonts, &look),
            Err(PngError::TooLarge { .. })
        ));
        let bad = Look::default().text_size(f32::NAN);
        assert!(matches!(
            frame_png(&frame, None, &theme, &fonts, &bad),
            Err(PngError::InvalidTextSize { .. })
        ));
    }
}
