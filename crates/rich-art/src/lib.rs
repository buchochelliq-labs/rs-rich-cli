//! # rich-art
//!
//! Art renderables for the [`rich`] terminal library: **FIGlet-style text
//! banners** (in the spirit of `figlet(6)` / `pyfiglet`), and with the image
//! features, pictures as ASCII, Braille, half-blocks, quadrants, Sixel,
//! Kitty's or iTerm2's graphics, animations, and perceptual image diffs.
//!
//! **Guide:** [the guide's rich-art
//! section](https://buchochelliq-labs.github.io/rs-rich-cli/guide/art/) on the
//! rs-rich site shows it in use; these pages are the API reference.
//!
//! This crate is **not** a port of anything upstream. `rich` itself has no
//! banner support, so this is a local feature and lives outside the faithful
//! mirror (see [`AGENTS.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.2/AGENTS.md)).
//!
//! ```
//! use rich::Console;
//! use rich_art::Figlet;
//!
//! let console = Console::builder().width(40).build();
//! let text = console.render_to_string(&Figlet::new("Hi"));
//! assert!(text.contains("| |_| | |"));
//! ```
//!
//! A banner is a normal renderable, so it composes with the rest of `rich` —
//! wrap it in a `Panel`, style it, export it to SVG, and so on.
//!
//! # Features
//!
//! None is on by default: banners need nothing beyond `rs-rich`.
//!
//! | Feature | Adds |
//! |---|---|
//! | `image` | [`Raster`], [`decode`], [`ImageArt`] and the ASCII, Braille, half-block and quadrant renderables, [`graphics`], [`diff`]; `image` (PNG, JPEG, GIF, WebP decoders) and rs-rich-plugin-api |
//! | `image-interop` | conversions between [`Raster`] and `image` 0.25's `DynamicImage` and `RgbaImage` |
//! | `avif` | AVIF decoding, through `image`'s `avif-native`, which links the C library libdav1d |
//! | `animation` | [`AnimatedArt`] and [`Stage`]: GIF, animated WebP and APNG playback (named `gif` before 0.1.0) |
//! | `sixel` | [`SixelArt`], [`sixel`]'s encoders, Sixel through [`ImageArt`]; `icy_sixel` |
//! | `kitty` | [`kitty`]: the Kitty graphics protocol with Unicode placeholders; `flate2` |
//! | `iterm` | [`iterm`]: iTerm2's inline images (also WezTerm's) |
//! | `picture` | [`picture`]: pictures with an id, for painters that place them; turns on `sixel`, `kitty` and `iterm` |
//! | `frames` | [`tiles`] and the frame pacing of [`picture`]: video frames on `picture` |
//!
//! Each image feature turns on `image`. `ImageMode::{Sixel, Kitty, Iterm}`
//! exist without their features and report
//! [`ImageArtError::FeatureNotEnabled`], so enums do not change shape with
//! features.
//!
//! # Dependencies and SemVer
//!
//! rs-rich is a public dependency (`Renderable`, `Console`, `Segment`,
//! `Style` and `Color` are in the API), and so is rs-rich-plugin-api with
//! `image` (`TargetCapabilities`, `CellPixels`, `RenderEnvironment`): a
//! major of either is a major of rs-rich-art. In turn a major of
//! rs-rich-art is a major of rs-rich-micro, rs-rich-intuituive and
//! Noctiluca, whose APIs name its types. `image`, `icy_sixel` and `flate2`
//! are private: none of their types is in the API (but for `image-interop`'s
//! conversions, which follow `image` 0.25; a later `image` major gets a
//! feature of its own beside it). [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.2/crates/rich-art/tests/dependencies.rs) pins the list.
//!
//! Every public type is `Send + Sync` ([`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.2/crates/rich-art/tests/auto_traits.rs)), but for
//! [`graphics::Frames`]: an iterator over a decoder that borrows the bytes
//! it reads, used on the thread that made it, as `image`'s own frame
//! iterators are. No public trait is defined here.
//!
//! # Environment
//!
//! Without a render environment on the console (rs-rich-ext's
//! `RenderTarget`), [`console_capabilities`] and [`picture::Pixels::detect`]
//! read these variables, by rs-rich-ext's rules (one table of cases is
//! checked against both crates):
//!
//! | Variable | Read as |
//! |---|---|
//! | `RICH_GRAPHICS` | `none`/`0`/`no`/`off`/`false`, `sixel`, `kitty`, `iterm`/`iterm2`: the protocol, confirmed |
//! | `RICH_SIXEL` | `1`/`true`/`yes`/`on` or `0`/`false`/`no`/`off`: Sixel on, or graphics off |
//! | `TMUX`, `STY` | inside tmux or GNU screen: no graphics (passthrough is not attempted) |
//! | `TERM` | naming `sixel`, `mlterm` or `foot`: Sixel; `xterm-kitty`: Kitty; naming `ghostty`: Kitty |
//! | `TERM_PROGRAM` | `ghostty`: Kitty; `iTerm.app`: iTerm2's; `WezTerm`: iTerm2's and Sixel; `mintty`: Sixel |
//! | `KITTY_WINDOW_ID` | Kitty |
//! | `WT_SESSION` | Windows Terminal: Sixel, unless `TERM_PROGRAM` names another terminal (VS Code inherits it from a Windows Terminal it was started in) |
//! | `SSH_CONNECTION`, `SSH_TTY` | with `frames`: [`picture::ByteBudget::guess`] assumes a slower link |
//!
//! These are hints. A program that can ask the terminal
//! (rs-rich-ext's `graphics::query_graphics`, on Unix and on Windows, as
//! rs-rich-intuituive's `ImagePresentation::probe` does) trusts its answer
//! over them; the two overrides still come first. VS Code's terminal shows
//! Sixel and iTerm2's images only with its `terminal.integrated.enableImages`
//! setting on, which no variable says.
//!
//! The names and accepted values hold for 1.x; new values may be added in a
//! minor release, and unrecognised values are ignored.
//!
//! # Limits
//!
//! | Bound | Default | Where |
//! |---|---|---|
//! | Pixels a decoded picture may have, checked from its header | 2²⁵ | [`decode::DecodeLimits::max_pixels`] |
//! | Bytes a decode may allocate (an animation's frames together) | 512 MiB | [`decode::DecodeLimits::max_bytes`] |
//! | Frames an animation may have | 4096 | [`decode::DecodeLimits::max_frames`] |
//! | Pixels a picture may have for a full-size conversion | 2²⁵ | [`ImageArt::max_pixels`] |
//! | Pixels each image of a diff may have | 2²⁵ | [`DiffSettings::max_pixels`] |
//! | A diff's blur radius | 256 | [`DiffSettings::MAX_BLUR`] |
//! | Cells an explicit image size may ask for | 2¹⁸ | [`MAX_CELLS`] |
//! | A Sixel, Kitty or iTerm2 raster | 16 megapixels | `sixel::MAX_PIXELS` |
//! | A FIGfont's height | 256 rows | [`FigletFont::MAX_HEIGHT`] |
//! | An animation's frames for `graphics` | 64 MiB, 256 frames | [`graphics::FrameBudget`] |
//!
//! A limit only grows in a minor release. Over one, a typed error says so
//! ([`decode::DecodeError::TooLarge`], [`ImageArtError::PictureTooLarge`],
//! [`DiffError::TooLarge`], [`FontError::BadHeader`]); nothing panics.
//!
//! # Formats and what the output promises
//!
//! - **Pictures read**: PNG, JPEG, GIF and WebP, AVIF with `avif`; APNG,
//!   animated GIF and animated WebP as animations. These are read in 1.x;
//!   another format may be added in a minor release, and one leaves only in
//!   a major. Formats a program's own `image` features add through Cargo's
//!   feature unification are not promised.
//! - **FIGfonts**: the `flf2a` header (hard blank, height, old layout,
//!   comment count, full layout), characters 32–126, the seven Deutsch
//!   characters and code-tagged characters (decimal, `0x`, octal), UTF-8 or
//!   Latin-1 ([`FigletFont::from_bytes`]). The baseline, maximum length,
//!   print direction and code-tag count are ignored; zip-compressed and
//!   TOIlet fonts and vertical smushing are not read. A font that parses in
//!   1.0 parses in 1.x; support for an ignored field or a new container may
//!   come in a minor. Banner output for the bundled font is pinned to
//!   pyfiglet 1.0.4's by `tests/golden/figlet.tsv` (captured with
//!   [`scripts/capture_figlet.py`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.2/scripts/capture_figlet.py)) and changes only to fix a parity bug.
//!   [`STANDARD_FONT`] stays; more bundled fonts may come in a minor.
//! - **Rendered pictures** are this crate's own output, not upstream's: the
//!   cells or pixels a picture renders to may change in any minor release
//!   (better resampling, dithering, palettes), and are deterministic within
//!   a version. What is promised is what the docs state exactly:
//!   [`ImageColorMode`]'s palette rules, [`Dither`]'s kernels, the
//!   [`ImageFit`] and [`ImageAnchor`] geometry, and the limits above.
//! - **Image diffs** have no written format: [`DiffReport`]'s fields keep
//!   their meaning in 1.x, and [`tests/imagediff_parity.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.2/crates/rich-art/tests/imagediff_parity.rs) checks the numbers
//!   against the Python oracle, [`scripts/image_diff.py`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.2/scripts/image_diff.py). A JSON report, if
//!   one is added, will carry a schema version.
//! - **Terminal graphics** ([`kitty`], [`iterm`], [`sixel`]) promise their
//!   protocol and its documented keys, not exact bytes.

// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]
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
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use image_color::{ColorDistance, Dither, ImageColorMode};

#[cfg(feature = "image")]
mod imagediff;

#[cfg(feature = "sixel")]
mod sixel_art;

/// The Sixel encoders: RGBA or palette-indexed pixels to a Sixel escape,
/// and the raster cap. [`SixelArt`] is the renderable.
#[cfg(feature = "sixel")]
#[cfg_attr(docsrs, doc(cfg(feature = "sixel")))]
pub mod sixel {
    pub use crate::sixel_art::{MAX_PIXELS, encode_palette, encode_rgba, index_exact};
}

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub mod graphics;

#[cfg(feature = "image")]
mod resample;

#[cfg(feature = "kitty")]
#[cfg_attr(docsrs, doc(cfg(feature = "kitty")))]
pub mod kitty;

#[cfg(feature = "iterm")]
#[cfg_attr(docsrs, doc(cfg(feature = "iterm")))]
pub mod iterm;

#[cfg(feature = "picture")]
#[cfg_attr(docsrs, doc(cfg(feature = "picture")))]
pub mod picture;

#[cfg(feature = "frames")]
#[cfg_attr(docsrs, doc(cfg(feature = "frames")))]
pub mod tiles;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub mod cells;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub mod decode;

#[cfg(feature = "image")]
mod raster;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::raster::Raster;

#[cfg(feature = "animation")]
mod gif;

#[cfg(feature = "animation")]
mod stage;

pub use crate::figlet::{
    FigletFont, FigletJustify, FontError, HeaderField, HeaderProblem, STANDARD_FONT,
};

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::ascii::{AsciiArt, DEFAULT_RAMP};

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::block::BlockArt;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::braille::BrailleArt;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::quadrant::QuadrantArt;

#[cfg(feature = "sixel")]
#[cfg_attr(docsrs, doc(cfg(feature = "sixel")))]
pub use crate::sixel_art::SixelArt;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::image_art::{
    EncodeSource, ImageAnchor, ImageArt, ImageArtError, ImageBackground, ImageFit, ImageMode,
    ImageOptions, MAX_CELLS,
};

#[cfg(feature = "image")]
mod detect;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::detect::console_capabilities;

#[cfg(feature = "image")]
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use crate::imagediff::{DiffError, DiffRegion, DiffReport, DiffSettings, diff};

#[cfg(feature = "animation")]
#[cfg_attr(docsrs, doc(cfg(feature = "animation")))]
pub use crate::gif::{AnimatedArt, GifFrame, Repeat, show_cursor_sequence};

#[cfg(feature = "animation")]
#[cfg_attr(docsrs, doc(cfg(feature = "animation")))]
pub use crate::stage::{Stage, Until};

/// The README's examples, compiled and run as doctests.
#[cfg(all(doctest, feature = "animation"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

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
#[cfg_attr(docsrs, doc(cfg(feature = "image")))]
pub use transform::{ImageTransforms, Rotation};
