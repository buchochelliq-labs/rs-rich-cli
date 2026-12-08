//! Public image fitting and batch help contracts.
use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rich"))
        .arg("--no-config")
        .args(args)
        .env_remove("NO_COLOR")
        .env("COLUMNS", "80")
        .output()
        .unwrap()
}

#[test]
fn image_fit_requires_a_target_height() {
    let out = run(&["image", "missing.png", "--image-fit", "contain"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--image-fit requires --height"));
}

#[test]
fn image_options_reject_invalid_values_and_other_modes() {
    for (args, message) in [
        (
            vec!["image", "missing.png", "--image-fit", "squash"],
            "contain, cover, stretch or native",
        ),
        (
            vec!["image", "missing.png", "--image-background", "purple"],
            "#RRGGBB",
        ),
        (
            vec!["image", "missing.png", "--image-background", "#12345g"],
            "#RRGGBB",
        ),
        (
            vec!["--print", "hello", "--image-background", "#000000"],
            "only has an effect with --image",
        ),
    ] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn jobs_help_states_parallel_export_requirement() {
    let out = run(&["--help"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let jobs = text
        .lines()
        .find(|line| line.contains("--jobs <N>"))
        .unwrap();
    assert!(jobs.contains("Parallel file-export workers"), "{jobs}");
}

#[cfg(feature = "art")]
#[test]
fn image_fit_cli_routes_to_library_and_background_is_applied() {
    use rich_art::{ImageArt, ImageFit, ImageMode};
    let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(8, 2, |x, _| {
        if x < 3 {
            image::Rgba([0, 0, 0, 255])
        } else {
            image::Rgba([255, 0, 0, 0])
        }
    }));
    let path = std::env::temp_dir().join(format!("rich-fit-{}.png", std::process::id()));
    image.save(&path).unwrap();
    let console = rich::Console::builder()
        .width(80)
        .force_terminal(false)
        .color_system(None)
        .build();
    let mut outputs = Vec::new();
    for (name, fit) in [("contain", ImageFit::Contain), ("cover", ImageFit::Cover)] {
        let out = run(&[
            "image",
            path.to_str().unwrap(),
            "--image-mode",
            "ascii",
            "--width",
            "8",
            "--height",
            "4",
            "--image-fit",
            name,
            "--image-background",
            "#FFFFFF",
            "--no-color",
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let expected = console.render_to_string(
            &ImageArt::new(rich_art::Raster::from(image.clone()))
                .mode(ImageMode::Ascii)
                .width(8)
                .height(4)
                .fit(fit)
                .background([255, 255, 255]),
        );
        let actual = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            actual.trim_end_matches('\n'),
            expected.trim_end_matches('\n')
        );
        outputs.push(actual);
    }
    assert_ne!(
        outputs[0], outputs[1],
        "contain and cover must visibly differ"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn crop_anchor_requires_cover_and_rejects_invalid_names() {
    for (args, expected) in [
        (
            vec!["image", "missing.png", "--image-anchor", "top"],
            "requires --image-fit cover",
        ),
        (
            vec![
                "image",
                "missing.png",
                "--image-fit",
                "contain",
                "--height",
                "8",
                "--image-anchor",
                "top",
            ],
            "requires --image-fit cover",
        ),
        (
            vec!["image", "missing.png", "--image-anchor", "banana"],
            "--image-anchor requires center",
        ),
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
    }
}

#[cfg(feature = "art")]
#[test]
fn cli_crop_anchors_keep_different_edges_of_the_image() {
    let source = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(24, 4, |x, _| {
        let value = if x < 12 { 0 } else { 255 };
        image::Rgba([value, value, value, 255])
    }));
    let root = std::env::temp_dir().join(format!("rich-anchor-cli-{}.png", std::process::id()));
    source.save(&root).unwrap();
    let mut results = Vec::new();
    for anchor in ["left", "right"] {
        let output = run(&[
            "image",
            root.to_str().unwrap(),
            "--image-mode",
            "ascii",
            "--width",
            "4",
            "--height",
            "2",
            "--image-fit",
            "cover",
            "--image-anchor",
            anchor,
            "--no-color",
        ]);
        assert!(output.status.success(), "{output:?}");
        results.push(output.stdout);
    }
    std::fs::remove_file(root).unwrap();
    assert_ne!(results[0], results[1]);
}

#[cfg(feature = "art")]
#[test]
fn still_transforms_and_bayer_export_and_worker_options_are_effective() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbImage::from_pixel(4, 2, image::Rgb([128, 64, 192]))
        .save(&source)
        .unwrap();
    let export = temp.path().join("transformed.html");
    let output = run(&[
        "image",
        source.to_str().unwrap(),
        "--image-mode",
        "blocks",
        "--image-rotate",
        "90",
        "--image-flip-horizontal",
        "--image-grayscale",
        "--image-color",
        "ansi256",
        "--image-dither",
        "bayer4x4",
        "--width",
        "4",
        "--export-html",
        export.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = std::fs::read_to_string(export).unwrap();
    assert!(html.contains("▀"));
    assert!(!html.contains("\x1bP"));
    let invalid = run(&["image", source.to_str().unwrap(), "--image-rotate", "45"]);
    assert_eq!(invalid.status.code(), Some(2));
    let invalid = run(&["gif", "missing.gif", "--image-grayscale"]);
    assert_eq!(invalid.status.code(), Some(2));
}

#[cfg(feature = "art")]
#[test]
fn transform_config_and_cli_override_match_explicit_options() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbImage::from_fn(6, 2, |x, y| image::Rgb([x as u8 * 40, y as u8 * 200, 40]))
        .save(&source)
        .unwrap();
    let config = temp.path().join("config.toml");
    std::fs::write(&config, "[defaults]\nimage_rotate = 90\nimage_flip_horizontal = true\nimage_grayscale = true\nimage_color = 'ansi256'\nimage_dither = 'bayer4x4'\n").unwrap();
    let configured = std::process::Command::new(env!("CARGO_BIN_EXE_rich"))
        .args([
            "--config",
            config.to_str().unwrap(),
            "image",
            source.to_str().unwrap(),
            "--image-mode",
            "blocks",
            "--width",
            "6",
            "--no-image-grayscale",
            "--image-rotate",
            "270",
        ])
        .env_remove("NO_COLOR")
        .output()
        .unwrap();
    let explicit = run(&[
        "image",
        source.to_str().unwrap(),
        "--image-mode",
        "blocks",
        "--width",
        "6",
        "--image-rotate",
        "270",
        "--image-flip-horizontal",
        "--image-color",
        "ansi256",
        "--image-dither",
        "bayer4x4",
    ]);
    assert!(
        configured.status.success(),
        "{}",
        String::from_utf8_lossy(&configured.stderr)
    );
    assert!(explicit.status.success());
    assert_eq!(configured.stdout, explicit.stdout);
}

#[test]
fn new_image_options_reject_bad_values_combinations_and_other_modes() {
    for (args, message) in [
        (
            vec!["image", "missing.png", "--image-color", "ansi8"],
            "truecolor, ansi256, ansi16 or grayscale",
        ),
        (
            vec!["image", "missing.png", "--image-brightness", "-1"],
            "--image-brightness requires a finite number of at least 0",
        ),
        (
            vec!["image", "missing.png", "--image-contrast", "NaN"],
            "--image-contrast requires a finite number",
        ),
        (
            vec!["image", "missing.png", "--image-gamma", "0"],
            "--image-gamma requires a finite number greater than 0",
        ),
        (
            vec!["image", "missing.png", "--image-gamma", "bright"],
            "--image-gamma requires",
        ),
        (
            vec!["image", "missing.png", "--image-max-width", "0"],
            "--image-max-width requires a positive integer",
        ),
        (
            vec!["image", "missing.png", "--image-max-height", "-3"],
            "--image-max-height requires a positive integer",
        ),
        (
            vec!["image", "missing.png", "--image-mode", "tiles"],
            "quadrants",
        ),
        (
            vec![
                "image",
                "missing.png",
                "--image-mode",
                "braille",
                "--image-color",
                "ansi16",
            ],
            "which is monochrome",
        ),
        (
            vec!["image", "missing.png", "--image-background", "sky"],
            "--image-background requires #RRGGBB, default or checkerboard",
        ),
        (
            vec!["image", "missing.png", "--image-dither", "sierra"],
            "--image-dither requires none, floyd-steinberg, bayer4x4 or atkinson",
        ),
        (
            vec!["image", "missing.png", "--image-color-distance", "lab"],
            "--image-color-distance requires rgb or oklab",
        ),
        (
            vec!["image", "missing.png", "--image-color-distance", "oklab"],
            "--image-color-distance oklab requires --image-color ansi256, ansi16 or grayscale",
        ),
        (
            vec![
                "--print",
                "hi",
                "--image-color",
                "ansi16",
                "--image-color-distance",
                "oklab",
            ],
            "--image-color only has an effect with --image or --gif",
        ),
        (
            vec![
                "image",
                "missing.png",
                "--image-color",
                "truecolor",
                "--image-dither",
                "bayer4x4",
            ],
            "requires --image-color ansi256, ansi16 or grayscale",
        ),
        (
            vec!["--print", "hi", "--image-gamma", "2"],
            "--image-gamma only has an effect with --image",
        ),
        (
            vec!["--print", "hi", "--image-max-width", "4"],
            "--image-max-width only has an effect with --image",
        ),
    ] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// Sixel and GIF frames now take a reduced palette; only a usage error
/// (exit 2) would mean the combination was still rejected.
#[cfg(feature = "art")]
#[test]
fn reduced_palettes_are_accepted_for_sixel_and_gif() {
    for args in [
        vec![
            "image",
            "missing.png",
            "--image-mode",
            "sixel",
            "--image-color",
            "ansi16",
            "--image-dither",
            "atkinson",
            "--image-color-distance",
            "oklab",
        ],
        vec![
            "gif",
            "missing.gif",
            "--image-color",
            "grayscale",
            "--image-dither",
            "bayer4x4",
        ],
    ] {
        let out = run(&args);
        assert_ne!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("missing."),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(feature = "art")]
#[test]
fn new_image_options_route_to_the_library_exactly() {
    use rich_art::{
        ColorDistance, Dither, ImageArt, ImageBackground, ImageColorMode, ImageFit, ImageMode,
        ImageTransforms,
    };
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("source.png");
    let source = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(9, 7, |x, y| {
        image::Rgba([
            (x * 29) as u8,
            (y * 37) as u8,
            90,
            if x == 4 { 0 } else { 255 },
        ])
    }));
    source.save(&path).unwrap();
    let console = rich::Console::builder()
        .width(80)
        .force_terminal(false)
        .color_system(None)
        .build();
    let base = [
        "image",
        path.to_str().unwrap(),
        "--width",
        "8",
        "--image-brightness",
        "1.3",
        "--image-contrast",
        "0.8",
        "--image-gamma",
        "1.5",
    ];
    let transforms = ImageTransforms::default()
        .brightness(1.3)
        .contrast(0.8)
        .gamma(1.5);
    let cases: Vec<(Vec<&str>, ImageArt)> = vec![
        (
            vec![
                "--image-mode",
                "quadrants",
                "--image-color",
                "ansi16",
                "--image-dither",
                "floyd-steinberg",
            ],
            ImageArt::new(rich_art::Raster::from(source.clone()))
                .mode(ImageMode::Quadrants)
                .color_mode(ImageColorMode::Ansi16)
                .dither(Dither::FloydSteinberg),
        ),
        (
            vec![
                "--image-mode",
                "ascii",
                "--image-color",
                "grayscale",
                "--image-max-height",
                "2",
            ],
            ImageArt::new(rich_art::Raster::from(source.clone()))
                .mode(ImageMode::Ascii)
                .color_mode(ImageColorMode::Grayscale)
                .max_height(2),
        ),
        (
            vec![
                "--image-mode",
                "blocks",
                "--image-color",
                "ansi16",
                "--image-dither",
                "atkinson",
                "--image-color-distance",
                "oklab",
            ],
            ImageArt::new(rich_art::Raster::from(source.clone()))
                .mode(ImageMode::Blocks)
                .color_mode(ImageColorMode::Ansi16)
                .dither(Dither::Atkinson)
                .color_distance(ColorDistance::Oklab),
        ),
        (
            vec!["--image-mode", "blocks", "--image-background", "default"],
            ImageArt::new(rich_art::Raster::from(source.clone()))
                .mode(ImageMode::Blocks)
                .background_mode(ImageBackground::TerminalDefault),
        ),
        (
            vec![
                "--image-mode",
                "quadrants",
                "--height",
                "3",
                "--image-fit",
                "contain",
                "--image-background",
                "checkerboard",
            ],
            ImageArt::new(rich_art::Raster::from(source.clone()))
                .mode(ImageMode::Quadrants)
                .height(3)
                .fit(ImageFit::Contain)
                .background_mode(ImageBackground::Checkerboard),
        ),
        (
            vec![
                "--image-mode",
                "ascii",
                "--height",
                "3",
                "--image-fit",
                "stretch",
                "--image-max-width",
                "5",
            ],
            ImageArt::new(rich_art::Raster::from(source.clone()))
                .mode(ImageMode::Ascii)
                .height(3)
                .fit(ImageFit::Stretch)
                .max_width(5),
        ),
    ];
    for (extra, art) in cases {
        let mut args = base.to_vec();
        args.extend(&extra);
        args.push("--no-color");
        let out = run(&args);
        assert!(
            out.status.success(),
            "{extra:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let expected = console.render_to_string(&art.width(8).color(false).transforms(transforms));
        assert_eq!(
            String::from_utf8(out.stdout)
                .unwrap()
                .trim_end_matches('\n'),
            expected.trim_end_matches('\n'),
            "{extra:?}"
        );
    }
}

#[cfg(feature = "art")]
#[test]
fn new_image_options_load_from_config_and_validate_there() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbImage::from_fn(8, 6, |x, y| image::Rgb([x as u8 * 30, y as u8 * 40, 60]))
        .save(&source)
        .unwrap();
    let config = temp.path().join("config.toml");
    std::fs::write(
        &config,
        "[defaults]\nimage_color = 'grayscale'\nimage_dither = 'bayer4x4'\nimage_brightness = 2\nimage_gamma = 0.8\nimage_max_width = 5\n",
    )
    .unwrap();
    let configured = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args([
            "--config",
            config.to_str().unwrap(),
            "image",
            source.to_str().unwrap(),
        ])
        .args(["--image-mode", "quadrants", "--width", "8"])
        .env_remove("NO_COLOR")
        .output()
        .unwrap();
    let explicit = run(&[
        "image",
        source.to_str().unwrap(),
        "--image-mode",
        "quadrants",
        "--width",
        "8",
        "--image-color",
        "grayscale",
        "--image-dither",
        "bayer4x4",
        "--image-brightness",
        "2",
        "--image-gamma",
        "0.8",
        "--image-max-width",
        "5",
    ]);
    assert!(
        configured.status.success(),
        "{}",
        String::from_utf8_lossy(&configured.stderr)
    );
    assert!(explicit.status.success());
    assert_eq!(configured.stdout, explicit.stdout);
    let first = String::from_utf8(explicit.stdout).unwrap();
    assert_eq!(
        first.lines().next().unwrap().chars().count(),
        5,
        "{first:?}"
    );

    for bad in [
        "image_gamma = 0",
        "image_contrast = -1",
        "image_max_height = 0",
        "image_color = 'sepia'",
        "image_fit = 'squash'",
    ] {
        std::fs::write(&config, format!("[defaults]\n{bad}\n")).unwrap();
        // Rendering ignores the value with a warning (#963 item 5)...
        let out = Command::new(env!("CARGO_BIN_EXE_rich"))
            .args([
                "--config",
                config.to_str().unwrap(),
                "image",
                source.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{bad}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("ignored"),
            "{bad}: {out:?}"
        );
        // ...and `config validate` refuses it.
        let out = Command::new(env!("CARGO_BIN_EXE_rich"))
            .args(["config", "validate", "--config", config.to_str().unwrap()])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{bad}");
    }
}

#[cfg(feature = "art")]
#[test]
fn quadrant_diff_heatmaps_render_in_exports() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("rich-art/tests/fixtures");
    let temp = tempfile::tempdir().unwrap();
    let html = temp.path().join("diff.html");
    let out = run(&[
        "--diff",
        dir.join("halo-before.png").to_str().unwrap(),
        dir.join("halo-after.png").to_str().unwrap(),
        "--width",
        "40",
        "--image-mode",
        "quadrants",
        "--threshold",
        "100",
        "--export-html",
        html.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let document = std::fs::read_to_string(html).unwrap();
    assert!(
        document
            .chars()
            .any(|c| matches!(c, '▘' | '▀' | '▌' | '▛' | '▚' | '▜' | '▙' | '█')),
        "no quadrant glyphs in the export"
    );
}

#[cfg(feature = "art")]
#[test]
fn native_fit_renders_the_images_own_size_from_the_cli_and_config() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("icon.png");
    image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 30, y as u8 * 30, 90]))
        .save(&source)
        .unwrap();
    let path = source.to_str().unwrap();
    let grid = |out: &std::process::Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout.clone()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        (
            lines.iter().map(|l| l.chars().count()).max().unwrap_or(0),
            lines.len(),
        )
    };

    // Without native an 8×8 icon fills the 80-column width; with it, 8×4.
    let filled = run(&["image", path, "--image-mode", "blocks"]);
    assert_eq!(grid(&filled), (80, 40));
    let native = run(&[
        "image",
        path,
        "--image-mode",
        "blocks",
        "--image-fit",
        "native",
    ]);
    assert_eq!(grid(&native), (8, 4));
    // No --height needed; caps still apply.
    let capped = run(&[
        "image",
        path,
        "--image-mode",
        "blocks",
        "--image-fit",
        "native",
        "--image-max-width",
        "4",
    ]);
    assert_eq!(grid(&capped), (4, 2));
    let braille = run(&[
        "image",
        path,
        "--image-mode",
        "braille",
        "--image-fit",
        "native",
    ]);
    assert_eq!(grid(&braille), (4, 2));

    let config = temp.path().join("config.toml");
    std::fs::write(&config, "[defaults]\nimage_fit = 'native'\n").unwrap();
    let configured = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["--config", config.to_str().unwrap(), "image", path])
        .args(["--image-mode", "blocks"])
        .env_remove("NO_COLOR")
        .env("COLUMNS", "80")
        .output()
        .unwrap();
    assert_eq!(configured.stdout, native.stdout);

    // Anchors still need cover.
    let out = run(&[
        "image",
        path,
        "--image-fit",
        "native",
        "--image-anchor",
        "top",
    ]);
    assert_eq!(out.status.code(), Some(2));
}

/// A 1-pixel-wide, very tall image asked for millions of rows (and aborted
/// on allocation at 1x20000000); the derived grid is now bounded by
/// `rich_art::MAX_CELLS`, and an explicit size over it is an input error.
#[cfg(feature = "art")]
#[test]
fn a_tiny_tall_image_renders_a_bounded_grid() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("tall.png");
    image::GrayImage::new(1, 2_000_000).save(&png).unwrap();
    let png = png.to_str().unwrap();
    let out = run(&["--image", png, "--image-mode", "ascii"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines = out.stdout.split(|b| *b == b'\n').count();
    assert!(
        lines > 1 && lines <= rich_art::MAX_CELLS + 1,
        "{lines} lines"
    );

    let out = run(&["--image", png, "--width", "2000", "--height", "2000"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("cells"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
