#![cfg(feature = "art")]
//! `rich image` / `--image` / `--diff` with Kitty and iTerm2 (#707):
//! `--image-mode kitty|iterm`, and `auto` choosing them only on a terminal
//! that looks able to show them, falling back to cells everywhere else.
use std::process::Command;

/// A 40×20 PNG in a temporary file, unique per test.
fn picture(name: &str) -> std::path::PathBuf {
    use rich_art::image::{DynamicImage, Rgba, RgbaImage};
    let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(40, 20, |x, y| {
        Rgba([(x * 6) as u8, (y * 12) as u8, 90, 255])
    }));
    let path =
        std::env::temp_dir().join(format!("rich-graphics-{name}-{}.png", std::process::id()));
    image.save(&path).unwrap();
    path
}

fn piped(args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rich"));
    command
        .arg("--no-config")
        .args(args)
        .env_remove("NO_COLOR")
        .env_remove("TMUX")
        .env_remove("STY")
        .env("COLUMNS", "40");
    for (k, v) in env {
        command.env(k, v);
    }
    command.output().unwrap()
}

fn has_graphics(text: &str) -> bool {
    text.contains("\x1b_G") || text.contains("\x1b]1337") || text.contains('\u{10EEEE}')
}

#[test]
fn the_new_modes_parse_and_are_listed() {
    let out = piped(&["image", "x.png", "--image-mode", "sepia"], &[]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("auto, kitty, iterm, sixel"), "{stderr}");
    let help = String::from_utf8(piped(&["--help"], &[]).stdout).unwrap();
    let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("picture: kitty, iterm and sixel draw real pixels"),
        "{help}"
    );
}

#[test]
fn off_a_terminal_auto_draws_cells_and_explicit_modes_refuse() {
    let path = picture("pipe");
    let path = path.to_str().unwrap();
    // Even when the environment insists on Kitty or iTerm2.
    for graphics in ["kitty", "iterm"] {
        let out = piped(&["image", path], &[("RICH_GRAPHICS", graphics)]);
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!has_graphics(&text) && !text.trim().is_empty(), "{text:?}");
    }
    for mode in ["kitty", "iterm"] {
        let out = piped(&["image", path, "--image-mode", mode], &[]);
        assert_eq!(out.status.code(), Some(3), "{mode}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("require a terminal destination"),
            "{stderr}"
        );
    }
    // --diff downgrades rather than failing, as it does an explicit Sixel.
    let out = piped(&["--diff", path, path, "--image-mode", "kitty"], &[]);
    assert!(out.status.success());
    assert!(!has_graphics(&String::from_utf8_lossy(&out.stdout)));
}

#[test]
fn doctor_names_the_backend_kitty_would_get() {
    let out = piped(
        &["doctor", "--report", "json"],
        &[("RICH_GRAPHICS", "kitty")],
    );
    assert!(out.status.success());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["image"]["graphics_inferred"], "kitty");
    // Not a terminal: nothing but cells.
    assert_ne!(report["image"]["selected_mode"], "kitty");
}

#[cfg(unix)]
mod terminal {
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use portable_pty::{CommandBuilder, PtySize, native_pty_system};

    use super::{has_graphics, picture};

    /// Run `rich ARGS` on a 40×20 terminal; what it wrote (stdout and
    /// stderr both reach the terminal) and its exit code. `TERM` and
    /// `TERM_PROGRAM` come from `env`; the cell size is given, so nothing
    /// queries the terminal.
    fn on_terminal(args: &[&str], env: &[(&str, &str)]) -> (String, u32) {
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: 20,
                cols: 40,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_rich"));
        command.arg("--no-config");
        command.args(args);
        for name in [
            "NO_COLOR",
            "TMUX",
            "STY",
            "KITTY_WINDOW_ID",
            "TERM_PROGRAM",
            "RICH_GRAPHICS",
            "RICH_SIXEL",
            "WT_SESSION",
            "COLUMNS",
            "LINES",
        ] {
            command.env_remove(name);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("RICH_CELL_PIXELS", "10x20");
        for (k, v) in env {
            command.env(k, v);
        }
        let mut child = pty.slave.spawn_command(command).unwrap();
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().unwrap();
        let output = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&output);
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buffer[..read]);
            }
        });
        let end = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < end, "rich did not finish");
            std::thread::sleep(Duration::from_millis(10));
        };
        std::thread::sleep(Duration::from_millis(200));
        drop(pty.master);
        let text = String::from_utf8_lossy(&output.lock().unwrap()).into_owned();
        (text, status.exit_code())
    }

    #[test]
    fn kitty_draws_placeholders_sized_to_the_terminal() {
        let path = picture("kitty");
        let (out, code) = on_terminal(
            &["image", path.to_str().unwrap()],
            &[("TERM", "xterm-kitty")],
        );
        assert_eq!(code, 0, "{out:?}");
        // 40 columns of 10 px for a 2:1 picture: 400×200 px, 10 rows of 20.
        assert!(out.contains("\x1b_Ga=T,U=1,f=100,t=d,i="), "{out:.200?}");
        assert!(out.contains(",c=40,r=10,q=2,"), "{out:.200?}");
        assert_eq!(out.matches('\u{10EEEE}').count(), 400);
    }

    #[test]
    fn iterm2_and_wezterm_draw_inline_images() {
        let path = picture("iterm");
        for program in ["iTerm.app", "WezTerm"] {
            let (out, code) = on_terminal(
                &["image", path.to_str().unwrap()],
                &[("TERM_PROGRAM", program)],
            );
            assert_eq!(code, 0, "{out:?}");
            assert!(
                out.contains("\x1b]1337;File=inline=1;size="),
                "{program}: {out:.120?}"
            );
            assert!(
                out.contains(";width=40;height=10;preserveAspectRatio=1:"),
                "{out:.120?}"
            );
            assert!(!out.contains('\u{10EEEE}'));
        }
    }

    #[test]
    fn an_unknown_terminal_or_tmux_gets_cells() {
        let path = picture("cells");
        let path = path.to_str().unwrap();
        for env in [
            &[][..],
            &[("TERM", "xterm-kitty"), ("TMUX", "/tmp/tmux-0/default,1,0")][..],
            &[("TERM_PROGRAM", "iTerm.app"), ("STY", "1.pts-0.host")][..],
        ] {
            let (out, code) = on_terminal(&["image", path], env);
            assert_eq!(code, 0);
            assert!(!has_graphics(&out), "{env:?}: {out:.200?}");
            assert!(out.contains('▀') || out.contains('▄'), "{env:?}");
        }
        // Asked for by name inside tmux: sent, with a note that it may not
        // get through.
        let (out, code) = on_terminal(
            &["image", path, "--image-mode", "kitty"],
            &[("TERM", "xterm-kitty"), ("TMUX", "x")],
        );
        assert_eq!(code, 0);
        assert!(out.contains("passthrough is not attempted"), "{out:.200?}");
        assert!(out.contains("\x1b_Ga=T,"));
    }

    #[test]
    fn an_export_keeps_cells_while_the_terminal_gets_kitty() {
        let path = picture("export");
        let svg = std::env::temp_dir().join(format!("rich-graphics-{}.svg", std::process::id()));
        let (out, code) = on_terminal(
            &[
                "image",
                path.to_str().unwrap(),
                "--export-svg",
                svg.to_str().unwrap(),
            ],
            &[("TERM", "xterm-kitty")],
        );
        assert_eq!(code, 0, "{out:?}");
        assert!(out.contains("\x1b_Ga=T,"));
        let saved = std::fs::read_to_string(&svg).unwrap();
        assert!(!saved.contains('\u{10EEEE}'), "the SVG holds cells");
        assert!(saved.contains('▀') || saved.contains('▄'));
        let _ = std::fs::remove_file(svg);
    }

    #[test]
    fn diff_draws_its_heatmap_with_kitty() {
        let path = picture("diff");
        let path = path.to_str().unwrap();
        let (out, code) = on_terminal(&["--diff", path, path], &[("TERM", "xterm-kitty")]);
        assert_eq!(code, 0, "{out:?}");
        assert!(out.contains("\x1b_Ga=T,U=1,f=100,"), "{out:.200?}");
        assert!(out.contains("of the canvas changed perceptibly"));
    }
}
