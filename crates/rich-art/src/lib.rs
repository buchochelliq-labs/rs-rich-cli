//! # rich-art
//!
//! Art renderables for the [`rich`] terminal library: **FIGlet-style text
//! banners** (in the spirit of `figlet(6)` / `pyfiglet`), and with the `image`,
//! `animation` and `sixel` features, images as ASCII, Braille, half-blocks,
//! quadrants or Sixel, animated GIFs, and perceptual image diffs.
//!
//! This crate is **not** a port of anything upstream. `rich` itself has no
//! banner support, so this is a local feature and lives outside the faithful
//! mirror (see `AGENTS.md`). It depends only on [`rich`] — for the
//! [`Renderable`] trait — so it can be lifted into its own repository unchanged.
//!
//! ```no_run
//! use rich::Console;
//! use rich_art::Figlet;
//!
//! let console = Console::builder().build();
//! console.print(&Figlet::new("Hello"));
//! ```
//!
//! A banner is a normal renderable, so it composes with the rest of `rich` —
//! wrap it in a `Panel`, style it, export it to SVG, and so on.

// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(missing_docs)]
#![warn(clippy::return_self_not_must_use)]

pub mod animate;
mod figlet;

#[cfg(feature = "image")]
mod ascii;

#[cfg(feature = "image")]
mod block;

#[cfg(feature = "image")]
mod braille;

#[cfg(feature = "image")]
mod quadrant;

#[cfg(feature = "image")]
mod image_art;

#[cfg(feature = "image")]
mod image_color;

#[cfg(feature = "image")]
mod image_graphics;

#[cfg(feature = "image")]
pub use image_color::{ColorDistance, Dither, ImageColorMode};

#[cfg(feature = "image")]
mod imagediff;

#[cfg(feature = "sixel")]
mod sixel_art;

/// The Sixel encoders: RGBA or palette-indexed pixels to a Sixel escape,
/// and the raster cap. [`SixelArt`] is the renderable.
#[cfg(feature = "sixel")]
pub mod sixel {
    pub use crate::sixel_art::{MAX_PIXELS, encode_palette, encode_rgba, index_exact};
}

#[cfg(feature = "image")]
pub mod graphics;

#[cfg(feature = "image")]
mod resample;

#[cfg(feature = "kitty")]
pub mod kitty;

#[cfg(feature = "iterm")]
pub mod iterm;

#[cfg(feature = "picture")]
pub mod picture;

#[cfg(feature = "frames")]
pub mod tiles;

#[cfg(feature = "image")]
pub mod decode;

#[cfg(feature = "image")]
mod raster;

#[cfg(feature = "image")]
pub use crate::raster::Raster;

#[cfg(feature = "animation")]
mod gif;

#[cfg(feature = "animation")]
mod stage;

pub use crate::figlet::{
    FigletFont, FigletJustify, FontError, HeaderField, HeaderProblem, STANDARD_FONT,
};

#[cfg(feature = "image")]
pub use crate::ascii::{AsciiArt, DEFAULT_RAMP};

#[cfg(feature = "image")]
pub use crate::block::BlockArt;

#[cfg(feature = "image")]
pub use crate::braille::BrailleArt;

#[cfg(feature = "image")]
pub use crate::quadrant::QuadrantArt;

#[cfg(feature = "sixel")]
pub use crate::sixel_art::SixelArt;

#[cfg(feature = "image")]
pub use crate::image_art::{
    EncodeSource, ImageAnchor, ImageArt, ImageArtError, ImageBackground, ImageFit, ImageMode,
    ImageOptions, MAX_CELLS,
};

#[cfg(feature = "image")]
mod detect;

#[cfg(feature = "image")]
pub use crate::detect::console_capabilities;

#[cfg(feature = "image")]
pub use crate::imagediff::{DiffError, DiffRegion, DiffReport, DiffSettings, diff};

#[cfg(feature = "animation")]
pub use crate::gif::{AnimatedArt, GifFrame, Repeat, show_cursor_sequence};

#[cfg(feature = "animation")]
pub use crate::stage::{Stage, Until};

use rich::console::{Console, ConsoleOptions};
use rich::protocol::Renderable;
use rich::segment::Segment;
use rich::style::Style;

/// A block of text rendered as a FIGlet banner.
///
/// Sizing follows the console: the banner lays out to `options.max_width`, so a
/// long line wraps onto further banner rows exactly as `figlet` would.
#[must_use = "builder methods return a new value; it does nothing until it is rendered or used"]
pub struct Figlet {
    text: String,
    font: FigletFont,
    justify: FigletJustify,
    style: Option<Style>,
    /// Overrides the console width when set.
    width: Option<usize>,
}

/// Its size and options, not its pixels.
impl std::fmt::Debug for Figlet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Figlet")
            .field("text", &self.text)
            .field("font_height", &self.font.height())
            .field("justify", &self.justify)
            .field("style", &self.style)
            .field("width", &self.width)
            .finish()
    }
}

impl Figlet {
    /// A banner in the bundled `standard` font.
    pub fn new(text: impl Into<String>) -> Self {
        Figlet {
            text: text.into(),
            font: FigletFont::standard(),
            justify: FigletJustify::Left,
            style: None,
            width: None,
        }
    }

    /// Use an explicit font (see [`FigletFont::parse`]).
    pub fn font(mut self, font: FigletFont) -> Self {
        self.font = font;
        self
    }

    /// Position the banner within the available width.
    pub fn justify(mut self, justify: FigletJustify) -> Self {
        self.justify = justify;
        self
    }

    /// Paint the banner in a style.
    pub fn style(mut self, style: Style) -> Self {
        self.style = Some(style);
        self
    }

    /// Lay out to an explicit width instead of the console's.
    pub fn width(mut self, width: usize) -> Self {
        self.width = Some(width);
        self
    }

    /// The banner as plain text (the `figlet(1)` output), without rendering it
    /// through a console.
    pub fn to_text(&self, width: usize) -> String {
        self.font.render(&self.text, width, self.justify)
    }
}

impl Renderable for Figlet {
    fn rich_render(&self, _console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let width = self.width.unwrap_or(options.max_width);
        let banner = self.to_text(width);
        // `render` always terminates each row with a newline; split it back into
        // lines so the console controls the final separator.
        let lines: Vec<&str> = banner
            .strip_suffix('\n')
            .unwrap_or(&banner)
            .split('\n')
            .collect();
        let mut segments = Vec::new();
        let last = lines.len().saturating_sub(1);
        for (index, line) in lines.into_iter().enumerate() {
            segments.push(Segment::new(line.to_string(), self.style.clone()));
            if index != last {
                segments.push(Segment::line());
            }
        }
        segments
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich::color::ColorSystem;

    #[test]
    fn renders_a_banner_through_a_console() {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(80)
            .no_color(false)
            .build();
        let out = console.render_to_string(&Figlet::new("Hi").width(80));
        // The `standard` font draws `Hi` with these strokes.
        assert!(out.contains("| | | (_)"), "got:\n{out}");
        assert!(out.contains("|_| |_|_|"), "got:\n{out}");
    }

    #[test]
    fn style_is_applied_to_every_row() {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(80)
            .no_color(false)
            .build();
        let banner = Figlet::new("Hi")
            .width(80)
            .style(Style::parse("bold red").unwrap());
        let out = console.render_to_string(&banner);
        assert!(out.contains("\x1b[1;31m"), "expected bold red, got:\n{out}");
    }

    #[test]
    fn to_text_matches_the_renderable() {
        let banner = Figlet::new("Hi");
        assert!(banner.to_text(80).starts_with(" _   _ _ \n"));
    }
}

#[cfg(feature = "image")]
mod transform;

#[cfg(feature = "image")]
pub use transform::{ImageTransforms, Rotation};
