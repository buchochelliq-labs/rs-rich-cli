//! [`ImageArt`](crate::ImageArt)'s Kitty and iTerm2 modes: a raster fitted
//! to a grid of cells, drawn through [`crate::kitty`] or [`crate::iterm`].
//!
//! - **Kitty** sends the picture once, as a PNG under a fresh image id with
//!   a virtual placement of `cols × rows` cells (`a=T,U=1`, chunked at 4096
//!   base64 bytes, `q=2` so the terminal never answers), then prints one
//!   row of Unicode placeholder cells per row, in the foreground colour
//!   that names the id. The picture is real cells: it composes inside a
//!   panel or a table, scrolls with the text, and the next picture printed
//!   leaves it alone. A process takes its ids in turn from a random start,
//!   so its pictures never share one until the range is used up (2²⁴ − 1
//!   ids, or 240 on a 256-colour console, ids 16 to 255), and two runs in
//!   one terminal (whose earlier picture is still in the scrollback)
//!   rarely meet.
//! - **iTerm2** writes `OSC 1337 ; File=` with the picture's width and
//!   height in cells, then ends the line, as `imgcat` does: the terminal
//!   draws at the cursor and moves it below the picture. The picture takes
//!   no cells as far as the console knows, so it does not belong inside a
//!   panel.
//!
//! Both are control output a recorded export cannot show, which is why
//! `Auto` never picks them off a terminal or on a recording console.

use image::RgbaImage;
use rich::console::Console;
use rich::segment::Segment;

use crate::image_art::{ImageArtError, ImageMode};

/// The most rows or columns Kitty's placeholders can number: one
/// diacritic each, of 297.
pub(crate) const KITTY_MAX_CELLS: usize = 297;

/// A raster of exactly `cols × rows` cells' pixels.
#[cfg_attr(not(any(feature = "kitty", feature = "iterm")), allow(dead_code))]
pub(crate) struct GraphicsPicture {
    pub(crate) raster: RgbaImage,
    pub(crate) cols: usize,
    pub(crate) rows: usize,
}

/// The segments that draw `picture` through `mode` (Kitty or iTerm2).
pub(crate) fn render(
    mode: ImageMode,
    picture: GraphicsPicture,
    console: &Console,
) -> Result<Vec<Segment>, ImageArtError> {
    match mode {
        ImageMode::Kitty => kitty(picture, console),
        _ => iterm(picture),
    }
}

#[cfg(feature = "kitty")]
fn kitty(picture: GraphicsPicture, console: &Console) -> Result<Vec<Segment>, ImageArtError> {
    use rich::color::ColorSystem;
    use rich::style::Style;

    // The placeholder cells name the image by their foreground colour, so
    // the console must be able to write it exactly.
    let truecolor = match console.color_system() {
        _ if console.no_color() => return Err(ImageArtError::GraphicsNeedColor),
        Some(ColorSystem::Truecolor) => true,
        Some(ColorSystem::EightBit) => false,
        _ => return Err(ImageArtError::GraphicsNeedColor),
    };
    let id = next_id(truecolor);
    let color = crate::kitty::id_color(id, truecolor).ok_or(ImageArtError::GraphicsNeedColor)?;
    let png = crate::graphics::encode_png_checked(&picture.raster).map_err(|error| {
        ImageArtError::EncodeFailed {
            mode: ImageMode::Kitty,
            source: Some(std::sync::Arc::new(error)),
        }
    })?;
    let style = Style::new().with_color(color);
    let mut segments = Vec::with_capacity(picture.rows * 2 + 1);
    segments.push(Segment::control(crate::kitty::transmit(
        id,
        &png,
        picture.cols,
        picture.rows,
    )));
    for row in 0..picture.rows {
        let cells =
            crate::kitty::placeholder_row(row, picture.cols).ok_or(ImageArtError::TooLarge)?;
        segments.push(Segment::new(cells, Some(style.clone())));
        segments.push(Segment::line());
    }
    Ok(segments)
}

#[cfg(not(feature = "kitty"))]
fn kitty(_picture: GraphicsPicture, _console: &Console) -> Result<Vec<Segment>, ImageArtError> {
    Err(ImageArtError::FeatureNotEnabled {
        mode: ImageMode::Kitty,
        feature: "kitty",
    })
}

#[cfg(feature = "iterm")]
fn iterm(picture: GraphicsPicture) -> Result<Vec<Segment>, ImageArtError> {
    let png = crate::graphics::encode_png_checked(&picture.raster).map_err(|error| {
        ImageArtError::EncodeFailed {
            mode: ImageMode::Iterm,
            source: Some(std::sync::Arc::new(error)),
        }
    })?;
    Ok(vec![
        Segment::control(crate::iterm::inline_image(&png, picture.cols, picture.rows)),
        Segment::line(),
    ])
}

#[cfg(not(feature = "iterm"))]
fn iterm(_picture: GraphicsPicture) -> Result<Vec<Segment>, ImageArtError> {
    Err(ImageArtError::FeatureNotEnabled {
        mode: ImageMode::Iterm,
        feature: "iterm",
    })
}

/// Something different each call and each process: the process id, the
/// time, and a counter.
#[cfg_attr(not(feature = "kitty"), allow(dead_code))]
fn seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or_default();
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    u64::from(std::process::id()) << 40 ^ nanos ^ count.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// This process's next Kitty image id: ids are handed out in turn from a
/// random start, so no id is reused (and no earlier picture, still on
/// screen, replaced) until every id in the range has been.
#[cfg_attr(not(feature = "kitty"), allow(dead_code))]
fn next_id(truecolor: bool) -> u32 {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};
    static START: OnceLock<u64> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let start = *START.get_or_init(seed);
    nth_id(truecolor, start, NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The `n`th id after the one `start` picks, wrapping within the range.
#[cfg_attr(not(feature = "kitty"), allow(dead_code))]
pub(crate) fn nth_id(truecolor: bool, start: u64, n: u64) -> u32 {
    let (low, size) = if truecolor {
        (1u64, (1u64 << 24) - 1)
    } else {
        (16, 240)
    };
    let first = u64::from(fresh_id(truecolor, start)) - low;
    ((first + n % size) % size + low) as u32
}

/// A Kitty image id from `seed`: 1 to 2²⁴ − 1 for a truecolour console,
/// 16 to 255 for a 256-colour one (the ids a placeholder's colour can
/// name).
#[cfg_attr(not(feature = "kitty"), allow(dead_code))]
pub(crate) fn fresh_id(truecolor: bool, seed: u64) -> u32 {
    // SplitMix64's finaliser, so neighbouring seeds land far apart.
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    if truecolor {
        (z % ((1 << 24) - 1)) as u32 + 1
    } else {
        (z % 240) as u32 + 16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_stay_in_the_range_a_colour_can_name() {
        for seed in 0..2000u64 {
            let id = fresh_id(true, seed);
            assert!((1..1 << 24).contains(&id), "{id}");
            let id = fresh_id(false, seed);
            assert!((16..=255).contains(&id), "{id}");
        }
        assert_ne!(fresh_id(true, 1), fresh_id(true, 2));
    }

    #[test]
    fn a_process_never_reuses_an_id_before_the_range_runs_out() {
        use std::collections::HashSet;
        for start in [0u64, 7, u64::MAX] {
            let ids: HashSet<u32> = (0..240).map(|n| nth_id(false, start, n)).collect();
            assert_eq!(ids.len(), 240);
            assert!(ids.iter().all(|id| (16..=255).contains(id)));
            assert_eq!(nth_id(false, start, 240), nth_id(false, start, 0));
            let ids: HashSet<u32> = (0..5000).map(|n| nth_id(true, start, n)).collect();
            assert_eq!(ids.len(), 5000);
            assert!(ids.iter().all(|id| (1..1 << 24).contains(id)));
        }
        // Wrapping at the top of the truecolour range stays in it.
        let top = u64::from((1 << 24) - 1 - fresh_id(true, 0));
        assert_eq!(nth_id(true, 0, top), (1 << 24) - 1);
        assert_eq!(nth_id(true, 0, top + 1), 1);
    }
}
