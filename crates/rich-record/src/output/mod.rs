//! Turning snapshots and timelines into files, and rendered output into
//! PNG.

#[cfg(feature = "record")]
pub(crate) mod cast;
pub(crate) mod emoji;
#[cfg(feature = "record")]
pub(crate) mod html;
pub(crate) mod png;
pub(crate) mod raster;
#[cfg(feature = "record")]
pub(crate) mod svg;
#[cfg(feature = "record")]
pub(crate) mod video;

pub use png::{PngError, frame_png, segments_png};
pub use raster::{FontError, Fonts, MAX_PIXELS};

/// How stills, video and the page are presented: the window frame and its
/// title, a caption under the terminal, the key overlay, and the text
/// sizes. The one presentation type: a tape's `Set WindowFrame`, `Set
/// Caption`, `Set KeyOverlay`, `Set Title` and `Set FontSize` fill one in,
/// and [`segments_png`] and [`Snapshot::to_png`](crate::Snapshot::to_png)
/// take one.
///
/// ```
/// use rich_record::render::Look;
///
/// let look = Look::default().title("Demo").window(false).caption("Save, and it redraws");
/// assert_eq!(look.caption.as_deref(), Some("Save, and it redraws"));
/// assert!(look.key_overlay);
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Look {
    /// The window's title (default none).
    pub title: String,
    /// Draw the window frame: title bar and buttons (default on).
    pub window: bool,
    /// A line of text under stills, video and the page's player (default
    /// none).
    pub caption: Option<String>,
    /// Show each key as it is pressed, in video and the page's player
    /// (default on).
    pub key_overlay: bool,
    /// The text size of stills and PNGs, in pixels (default 28).
    pub text_size: f32,
    /// The text size of video frames, in pixels (default 16, a tape's
    /// `Set FontSize`).
    pub video_text_size: f32,
}

/// The text size of stills and PNGs unless a [`Look`] sets one, in pixels.
pub(crate) const STILL_TEXT_SIZE: f32 = 28.0;
/// The text size of video frames unless a [`Look`] or tape sets one, in
/// pixels.
pub(crate) const VIDEO_TEXT_SIZE: u16 = 16;

impl Default for Look {
    fn default() -> Look {
        Look {
            title: String::new(),
            window: true,
            caption: None,
            key_overlay: true,
            text_size: STILL_TEXT_SIZE,
            video_text_size: f32::from(VIDEO_TEXT_SIZE),
        }
    }
}

impl Look {
    /// The window's title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Look {
        self.title = title.into();
        self
    }

    /// Draw the window frame, or not.
    #[must_use]
    pub fn window(mut self, on: bool) -> Look {
        self.window = on;
        self
    }

    /// A caption under the terminal; an empty one is none.
    #[must_use]
    pub fn caption(mut self, caption: impl Into<String>) -> Look {
        self.caption = Some(caption.into()).filter(|c| !c.is_empty());
        self
    }

    /// Show keys as they are pressed, or not.
    #[must_use]
    pub fn key_overlay(mut self, on: bool) -> Look {
        self.key_overlay = on;
        self
    }

    /// The text size of stills and PNGs, in pixels.
    #[must_use]
    pub fn text_size(mut self, size: f32) -> Look {
        self.text_size = size;
        self
    }

    /// The text size of video frames, in pixels.
    #[must_use]
    pub fn video_text_size(mut self, size: f32) -> Look {
        self.video_text_size = size;
        self
    }

    /// How a still is drawn.
    pub(crate) fn still(&self) -> raster::Frame<'_> {
        raster::Frame {
            title: &self.title,
            key: None,
            size: self.text_size,
            window: self.window,
            caption: self.caption.as_deref(),
        }
    }

    /// How a video frame is drawn, with `key` in the overlay.
    #[cfg(feature = "record")]
    pub(crate) fn video<'a>(&'a self, key: Option<&'a str>) -> raster::Frame<'a> {
        raster::Frame {
            title: &self.title,
            key,
            size: self.video_text_size,
            window: self.window,
            caption: self.caption.as_deref(),
        }
    }
}
