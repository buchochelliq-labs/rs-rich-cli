#![cfg(all(feature = "kitty", feature = "iterm"))]
//! `ImageMode::Kitty` and `ImageMode::Iterm` (#707): the escapes byte by
//! byte (placement, chunking, base64), the cell grid they take, the
//! detection `Auto` resolves against, and the fallback to cells wherever a
//! picture could not be shown.

use std::collections::HashMap;

use rich::Console;
use rich::color::{Color, ColorSystem};
use rich::segment::Segment;
use rich_art::graphics::CellPixels;
use rich_art::image::{DynamicImage, Rgba, RgbaImage};
use rich_art::{ImageArt, ImageArtError, ImageFit, ImageMode, RenderCapabilities};

fn console(width: usize, height: usize) -> Console {
    Console::builder()
        .force_terminal(true)
        .color_system(Some(ColorSystem::Truecolor))
        .no_color(false)
        .width(width)
        .height(height)
        .build()
}

/// A picture with no two pixels alike, so PNG cannot shrink it much.
fn noise(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |x, y| {
        let n = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503);
        Rgba([n as u8, (n >> 8) as u8, (n >> 16) as u8, 255])
    }))
}

fn solid(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(
        width,
        height,
        Rgba([200, 40, 10, 255]),
    ))
}

fn render(art: &ImageArt, console: &Console) -> Result<Vec<Segment>, ImageArtError> {
    art.render(console, &console.options())
}

/// Standard base64, decoded.
fn unbase64(data: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        other => panic!("not base64: {other}"),
    };
    let digits: Vec<u8> = data.bytes().filter(|&c| c != b'=').map(value).collect();
    digits
        .chunks(4)
        .flat_map(|c| {
            let n = c
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, &d)| n | u32::from(d) << (18 - 6 * i));
            [(n >> 16) as u8, (n >> 8) as u8, n as u8][..c.len() - 1].to_vec()
        })
        .collect()
}

/// A Kitty transmission split into its commands: each one's keys and
/// payload, after checking every command is an APC terminated by ST.
fn kitty_commands(escape: &str) -> Vec<(String, String)> {
    assert!(escape.starts_with("\x1b_G"), "{escape:.40?}");
    escape
        .split("\x1b_G")
        .skip(1)
        .map(|command| {
            let body = command.strip_suffix("\x1b\\").expect("ST-terminated");
            let (keys, payload) = body.split_once(';').unwrap_or((body, ""));
            (keys.to_string(), payload.to_string())
        })
        .collect()
}

fn key<'a>(keys: &'a str, name: &str) -> Option<&'a str> {
    keys.split(',')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
}

fn png_size(png: &[u8]) -> (u32, u32) {
    let image = rich_art::image::load_from_memory(png).expect("a PNG");
    (image.width(), image.height())
}

#[test]
fn kitty_transmits_once_then_prints_placeholder_rows() {
    let c = console(20, 40);
    let art = ImageArt::new(solid(100, 50))
        .mode(ImageMode::Kitty)
        .cell_pixels(CellPixels::new(10, 20));
    let segments = render(&art, &c).unwrap();

    // 20 columns of 10 px = 200 px wide; 50/100 of that = 100 px, 5 rows.
    let transmit = &segments[0];
    assert!(transmit.control, "the upload is a control segment");
    let commands = kitty_commands(&transmit.text);
    let (keys, _) = &commands[0];
    let id: u32 = key(keys, "i").unwrap().parse().unwrap();
    assert_eq!(
        keys,
        &format!("a=T,U=1,f=100,t=d,i={id},c=20,r=5,q=2,m=0"),
        "one command: a virtual placement of 20×5 cells, quiet"
    );
    let png = unbase64(&commands[0].1);
    assert_eq!(
        png_size(&png),
        (200, 100),
        "the raster is exactly the cells' pixels"
    );

    // Then one row of placeholders per cell row, coloured with the id.
    let rows: Vec<&Segment> = segments[1..]
        .iter()
        .filter(|s| !s.text.is_empty() && s.text != "\n")
        .collect();
    assert_eq!(rows.len(), 5);
    let colour = Color::from_rgb((id >> 16) as u8, (id >> 8) as u8, id as u8);
    for (row, segment) in rows.iter().enumerate() {
        assert_eq!(
            segment.text,
            rich_art::kitty::placeholder_row(row, 20).unwrap()
        );
        assert_eq!(
            segment.style.as_ref().and_then(|s| s.color().cloned()),
            Some(colour.clone())
        );
    }
    assert_eq!(segments.iter().filter(|s| s.text == "\n").count(), 5);

    // Through the console: the upload, then the placeholders in the id's
    // truecolour foreground (each render uploads under a fresh id).
    let out = c.render_to_string(&art);
    assert!(out.starts_with("\x1b_Ga=T,U=1,f=100,"));
    let upload = &out[..out.find("\x1b\\").unwrap() + 2];
    let id: u32 = key(&kitty_commands(upload)[0].0, "i")
        .unwrap()
        .parse()
        .unwrap();
    let sgr = format!(
        "\x1b[38;2;{};{};{}m",
        (id >> 16) as u8,
        (id >> 8) as u8,
        id as u8
    );
    assert!(out.contains(&sgr), "{out:.200?}");
}

#[test]
fn a_large_kitty_payload_is_chunked_at_4096_with_more_flags() {
    let c = console(60, 60);
    let art = ImageArt::new(noise(600, 600))
        .mode(ImageMode::Kitty)
        .cell_pixels(CellPixels::new(10, 20));
    let segments = render(&art, &c).unwrap();
    let commands = kitty_commands(&segments[0].text);
    assert!(commands.len() > 2, "{} chunks", commands.len());
    let (first, _) = &commands[0];
    assert!(first.starts_with("a=T,U=1,f=100,t=d,i="), "{first}");
    assert!(first.ends_with(",c=60,r=30,q=2,m=1"), "{first}");
    let mut payload = String::new();
    for (index, (keys, chunk)) in commands.iter().enumerate() {
        let last = index + 1 == commands.len();
        if index > 0 {
            // Continuations carry only the more flag.
            assert_eq!(keys, if last { "m=0" } else { "m=1" });
        }
        assert!(
            chunk.len() <= 4096 && chunk.len() % 4 == 0,
            "chunk {index}: {}",
            chunk.len()
        );
        if !last {
            assert_eq!(chunk.len(), 4096);
        }
        payload.push_str(chunk);
    }
    assert_eq!(png_size(&unbase64(&payload)), (600, 600));
}

#[test]
fn kitty_ids_differ_between_pictures_and_fit_256_colours() {
    let id = |c: &Console| {
        let art = ImageArt::new(solid(8, 8)).mode(ImageMode::Kitty);
        let segments = render(&art, c).unwrap();
        let commands = kitty_commands(&segments[0].text);
        key(&commands[0].0, "i").unwrap().parse::<u32>().unwrap()
    };
    let c = console(8, 24);
    let ids: std::collections::HashSet<u32> = (0..16).map(|_| id(&c)).collect();
    assert!(ids.len() > 12, "fresh ids: {ids:?}");
    let eight_bit = Console::builder()
        .force_terminal(true)
        .color_system(Some(ColorSystem::EightBit))
        .width(8)
        .build();
    for _ in 0..32 {
        assert!((16..=255).contains(&id(&eight_bit)));
    }
}

#[test]
fn iterm_draws_at_the_cursor_and_ends_the_line() {
    let c = console(20, 40);
    let art = ImageArt::new(solid(100, 50))
        .mode(ImageMode::Iterm)
        .cell_pixels(CellPixels::new(10, 20));
    let segments = render(&art, &c).unwrap();
    assert_eq!(segments.len(), 2);
    assert!(segments[0].control);
    assert_eq!(segments[1].text, "\n");
    let escape = &segments[0].text;
    let prefix = "\x1b]1337;File=inline=1;size=";
    assert!(escape.starts_with(prefix), "{escape:.60?}");
    let body = escape[prefix.len()..]
        .strip_suffix('\x07')
        .expect("BEL-terminated");
    let (args, data) = body.split_once(':').unwrap();
    let png = unbase64(data);
    assert_eq!(
        args,
        format!("{};width=20;height=5;preserveAspectRatio=1", png.len())
    );
    assert_eq!(png_size(&png), (200, 100));
}

#[test]
fn sizing_follows_the_console_and_keeps_the_shape() {
    let cell = CellPixels::new(10, 20);
    let grid = |art: ImageArt, c: &Console| {
        let segments = render(&art.mode(ImageMode::Kitty).cell_pixels(cell), c).unwrap();
        let keys = kitty_commands(&segments[0].text)[0].0.clone();
        (
            key(&keys, "c").unwrap().parse::<usize>().unwrap(),
            key(&keys, "r").unwrap().parse::<usize>().unwrap(),
        )
    };
    // The console's width, the image's shape.
    assert_eq!(
        grid(ImageArt::new(solid(100, 50)), &console(40, 100)),
        (40, 10)
    );
    // A tall picture is capped at the console's height less a row, and
    // narrowed to keep its shape.
    assert_eq!(
        grid(ImageArt::new(solid(50, 400)), &console(40, 21)),
        (5, 20)
    );
    // An explicit width never passes the console's.
    assert_eq!(
        grid(ImageArt::new(solid(100, 50)).width(200), &console(40, 100)),
        (40, 10)
    );
    // max_height caps a derived height too.
    assert_eq!(
        grid(
            ImageArt::new(solid(100, 50)).max_height(4),
            &console(40, 100)
        ),
        (16, 4)
    );
    // An explicit height is kept.
    assert_eq!(
        grid(ImageArt::new(solid(100, 50)).height(3), &console(40, 100)),
        (40, 3)
    );
    // Fitting fills the rectangle exactly.
    assert_eq!(
        grid(
            ImageArt::new(solid(100, 50))
                .fit(ImageFit::Cover)
                .width(12)
                .height(7),
            &console(40, 100)
        ),
        (12, 7)
    );
    // Native: the image's own pixels in whole cells.
    assert_eq!(
        grid(
            ImageArt::new(solid(95, 41)).fit(ImageFit::Native),
            &console(40, 100)
        ),
        (10, 3)
    );
    // Kitty's placeholders can number at most 297 rows or columns.
    let (cols, rows) = grid(ImageArt::new(solid(400, 10)), &console(400, 100));
    assert!(cols <= 297 && rows >= 1, "{cols}×{rows}");
}

#[test]
fn explicit_modes_refuse_what_they_cannot_draw() {
    let pipe = Console::builder()
        .force_terminal(false)
        .color_system(Some(ColorSystem::Truecolor))
        .width(20)
        .build();
    for mode in [ImageMode::Kitty, ImageMode::Iterm] {
        let art = ImageArt::new(solid(8, 8)).mode(mode);
        assert_eq!(
            render(&art, &pipe),
            Err(ImageArtError::NonTerminalDestination)
        );
        // The renderable never fails: it draws ASCII, with no escape.
        let out = pipe.render_to_string(&art);
        assert!(!out.contains('\x1b'), "{out:?}");
    }
    let colourless = Console::builder()
        .force_terminal(true)
        .no_color(true)
        .width(20)
        .build();
    let art = ImageArt::new(solid(8, 8)).mode(ImageMode::Kitty);
    assert_eq!(
        render(&art, &colourless),
        Err(ImageArtError::GraphicsNeedColor)
    );
    let sixteen = Console::builder()
        .force_terminal(true)
        .color_system(Some(ColorSystem::Standard))
        .width(20)
        .build();
    assert_eq!(
        render(&art, &sixteen),
        Err(ImageArtError::GraphicsNeedColor)
    );
}

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |name: &str| map.get(name).cloned()
}

#[test]
fn detection_reads_the_environment() {
    let detect = |pairs: &[(&str, &str)]| RenderCapabilities::detect(true, true, &env(pairs));
    let kitty = |pairs: &[(&str, &str)]| detect(pairs).kitty_supported;
    let iterm = |pairs: &[(&str, &str)]| detect(pairs).iterm_supported;

    assert!(kitty(&[("TERM", "xterm-kitty")]));
    assert!(kitty(&[
        ("KITTY_WINDOW_ID", "1"),
        ("TERM", "xterm-256color")
    ]));
    assert!(kitty(&[("TERM_PROGRAM", "ghostty")]));
    assert!(kitty(&[("TERM", "xterm-ghostty")]));
    assert!(iterm(&[("TERM_PROGRAM", "iTerm.app")]));
    assert!(iterm(&[("TERM_PROGRAM", "WezTerm")]));
    assert!(!kitty(&[("TERM_PROGRAM", "WezTerm")]));
    for plain in [
        &[("TERM", "xterm-256color")][..],
        &[("TERM_PROGRAM", "Apple_Terminal")],
        &[],
    ] {
        assert!(!kitty(plain) && !iterm(plain), "{plain:?}");
    }

    // Inside tmux or screen, passthrough is not attempted.
    assert!(!kitty(&[
        ("TERM", "xterm-kitty"),
        ("TMUX", "/tmp/tmux-1/default,1,0")
    ]));
    assert!(!iterm(&[
        ("TERM_PROGRAM", "iTerm.app"),
        ("STY", "1.pts-0.host")
    ]));

    // Overrides win, either way.
    assert!(kitty(&[("RICH_GRAPHICS", "kitty")]));
    assert!(kitty(&[("RICH_GRAPHICS", "kitty"), ("TMUX", "x")]));
    assert!(iterm(&[("RICH_GRAPHICS", "iTerm2")]));
    assert!(!kitty(&[
        ("RICH_GRAPHICS", "none"),
        ("TERM", "xterm-kitty")
    ]));
    assert!(!kitty(&[
        ("RICH_GRAPHICS", "sixel"),
        ("TERM", "xterm-kitty")
    ]));
    assert!(!iterm(&[
        ("RICH_SIXEL", "0"),
        ("TERM_PROGRAM", "iTerm.app")
    ]));

    // Off a terminal, nothing, whatever the environment says.
    let pipe = RenderCapabilities::detect(true, false, &env(&[("RICH_GRAPHICS", "kitty")]));
    assert!(!pipe.kitty_supported && !pipe.iterm_supported && !pipe.sixel_supported);
}

#[test]
fn auto_prefers_kitty_then_iterm_then_sixel_then_blocks() {
    let art = ImageArt::new(solid(4, 4));
    let caps = |kitty, iterm, sixel| RenderCapabilities {
        color: true,
        sixel_supported: sixel,
        kitty_supported: kitty,
        iterm_supported: iterm,
    };
    assert_eq!(art.resolve_mode(caps(true, true, true)), ImageMode::Kitty);
    assert_eq!(art.resolve_mode(caps(false, true, true)), ImageMode::Iterm);
    assert_eq!(art.resolve_mode(caps(false, false, true)), ImageMode::Sixel);
    assert_eq!(
        art.resolve_mode(caps(false, false, false)),
        ImageMode::Blocks
    );
    let colourless = RenderCapabilities {
        color: false,
        ..caps(true, true, true)
    };
    assert_eq!(art.resolve_mode(colourless), ImageMode::Ascii);
    // WezTerm, detected: iTerm2 before its Sixel.
    let wezterm = RenderCapabilities::detect(true, true, &env(&[("TERM_PROGRAM", "WezTerm")]));
    assert_eq!(art.resolve_mode(wezterm), ImageMode::Iterm);
}

/// Whether `segments` would write any graphics escape.
fn has_graphics(segments: &[Segment]) -> bool {
    segments.iter().any(|s| {
        s.text.contains("\x1b_G") || s.text.contains("\x1b]1337") || s.text.contains('\u{10EEEE}')
    })
}

#[test]
fn auto_draws_pictures_only_on_a_terminal_that_is_not_recording() {
    let caps = RenderCapabilities {
        color: true,
        kitty_supported: true,
        iterm_supported: true,
        sixel_supported: false,
    };
    let art = ImageArt::new(solid(16, 16)).capabilities(caps);
    let c = console(16, 40);
    assert!(has_graphics(&render(&art, &c).unwrap()));
    let iterm_only = art_with(RenderCapabilities {
        kitty_supported: false,
        ..caps
    });
    let segments = render(&iterm_only, &c).unwrap();
    assert!(segments[0].text.starts_with("\x1b]1337;File="));

    // A pipe: cells, whatever the capabilities say.
    let pipe = Console::builder()
        .force_terminal(false)
        .color_system(Some(ColorSystem::Truecolor))
        .width(16)
        .build();
    let segments = render(&art, &pipe).unwrap();
    assert!(!has_graphics(&segments) && !segments.is_empty());

    // A recording console (exported to text, SVG or HTML): cells too.
    let recording = Console::builder()
        .force_terminal(true)
        .color_system(Some(ColorSystem::Truecolor))
        .record(true)
        .width(16)
        .build();
    recording.print(&art);
    let text = recording.export_text_recorded(false, false).unwrap();
    assert!(
        !text.contains('\u{10EEEE}') && !text.contains('\x1b'),
        "{text:?}"
    );
    let svg = recording
        .export_svg_recorded(&rich::console::ExportSvgOptions::default())
        .unwrap();
    assert!(!svg.contains('\u{10EEEE}') && svg.contains("▀"));
}

fn art_with(caps: RenderCapabilities) -> ImageArt {
    ImageArt::new(solid(16, 16)).capabilities(caps)
}

#[test]
fn auto_falls_back_to_cells_on_a_console_kitty_cannot_name_an_image_on() {
    // Detected Kitty, but a 16-colour console cannot write the id colour:
    // Auto draws half blocks rather than failing.
    let caps = RenderCapabilities {
        color: true,
        kitty_supported: true,
        ..Default::default()
    };
    let sixteen = Console::builder()
        .force_terminal(true)
        .color_system(Some(ColorSystem::Standard))
        .width(8)
        .build();
    let segments = render(&art_with(caps), &sixteen).unwrap();
    assert!(!has_graphics(&segments));
    assert!(
        segments
            .iter()
            .any(|s| s.text.contains('▀') || s.text.contains('▄'))
    );
}

#[test]
fn a_kitty_picture_is_real_cells_inside_a_panel() {
    let c = console(14, 40);
    let art = ImageArt::new(solid(40, 20))
        .mode(ImageMode::Kitty)
        .cell_pixels(CellPixels::new(10, 20));
    let panel = rich::Panel::new(Box::new(art));
    let out = c.render_to_string(&panel);
    let lines: Vec<&str> = out.lines().collect();
    // Top border, the picture's rows, bottom border; each row's
    // placeholders sit between the borders.
    let rows = lines.iter().filter(|l| l.contains('\u{10EEEE}')).count();
    assert!(rows >= 1);
    for line in lines.iter().filter(|l| l.contains('\u{10EEEE}')) {
        assert!(line.contains('│'), "{line:?}");
        // 14 columns less two borders and two padding cells.
        assert_eq!(line.matches('\u{10EEEE}').count(), 10, "{line:?}");
    }
}
