//! `Send` and `Sync` of rs-rich-art's public types, asserted at compile time
//! (#954 item 19), as the other crates' are. Losing either on a type listed
//! here is a breaking change, so it fails this test's build rather than
//! passing unnoticed. Every public type is both today: none holds a `Cell`,
//! `RefCell` or `Rc`, and the picture statics are mutexes.

#![allow(dead_code)]

fn send_sync<T: Send + Sync>() {}

#[test]
fn banners_are_send_and_sync() {
    use rich_art::animate::{AnimatedBanner, BannerCell, BannerFrame, BannerPalette, Effect};
    use rich_art::{Figlet, FigletFont, FigletJustify, FontError, HeaderField, HeaderProblem};
    send_sync::<Figlet>();
    send_sync::<FigletFont>();
    send_sync::<FigletJustify>();
    send_sync::<FontError>();
    send_sync::<HeaderField>();
    send_sync::<HeaderProblem>();
    send_sync::<AnimatedBanner>();
    send_sync::<BannerFrame>();
    send_sync::<BannerCell>();
    send_sync::<BannerPalette>();
    send_sync::<Effect>();
}

#[cfg(feature = "image")]
#[test]
fn images_are_send_and_sync() {
    use rich_art::decode::{DecodeError, DecodeLimits};
    use rich_art::graphics::{AnimationFrame, CellPixels, FrameBudget};
    use rich_art::{
        AsciiArt, BlockArt, BrailleArt, ColorDistance, DiffError, DiffRegion, DiffReport,
        DiffSettings, Dither, ImageAnchor, ImageArt, ImageArtError, ImageBackground,
        ImageColorMode, ImageFit, ImageMode, ImageOptions, ImageTransforms, QuadrantArt, Raster,
        Rotation,
    };
    send_sync::<Raster>();
    send_sync::<DecodeError>();
    send_sync::<DecodeLimits>();
    send_sync::<AsciiArt>();
    send_sync::<BlockArt>();
    send_sync::<BrailleArt>();
    send_sync::<QuadrantArt>();
    send_sync::<ImageArt>();
    send_sync::<ImageArtError>();
    send_sync::<ImageOptions>();
    send_sync::<ImageMode>();
    send_sync::<ImageFit>();
    send_sync::<ImageAnchor>();
    send_sync::<ImageBackground>();
    send_sync::<ImageColorMode>();
    send_sync::<Dither>();
    send_sync::<ColorDistance>();
    send_sync::<ImageTransforms>();
    send_sync::<Rotation>();
    send_sync::<DiffReport>();
    send_sync::<DiffRegion>();
    send_sync::<DiffSettings>();
    send_sync::<DiffError>();
    send_sync::<AnimationFrame>();
    send_sync::<CellPixels>();
    send_sync::<FrameBudget>();
}

#[cfg(feature = "sixel")]
#[test]
fn sixel_is_send_and_sync() {
    send_sync::<rich_art::SixelArt>();
}

#[cfg(feature = "animation")]
#[test]
fn animations_are_send_and_sync() {
    use rich_art::{AnimatedArt, GifFrame, Repeat, Stage, Until};
    send_sync::<AnimatedArt>();
    send_sync::<GifFrame>();
    send_sync::<Repeat>();
    send_sync::<Stage>();
    send_sync::<Until>();
}

#[cfg(feature = "kitty")]
#[test]
fn kitty_is_send_and_sync() {
    use rich_art::kitty::{RawFormat, RawImage, Transmit};
    send_sync::<RawFormat>();
    send_sync::<RawImage<'static>>();
    send_sync::<Transmit>();
}

#[cfg(feature = "picture")]
#[test]
fn pictures_are_send_and_sync() {
    use rich_art::picture::{
        ImageView, KittyResource, Picture, PictureEncoding, PictureTag, PixelFormats, Pixels,
        Player,
    };
    send_sync::<Picture>();
    send_sync::<Player>();
    send_sync::<KittyResource>();
    send_sync::<ImageView>();
    send_sync::<PictureEncoding>();
    send_sync::<PictureTag>();
    send_sync::<PixelFormats>();
    send_sync::<Pixels>();
}

#[cfg(feature = "frames")]
#[test]
fn frames_are_send_and_sync() {
    use rich_art::picture::{ByteBudget, Pacer};
    use rich_art::tiles::{Tile, Tiler};
    send_sync::<Pacer>();
    send_sync::<ByteBudget>();
    send_sync::<Tile>();
    send_sync::<Tiler>();
}
