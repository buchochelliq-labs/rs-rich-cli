//! The terminal pane against a host that plays bytes back: output draws,
//! keys reach the program as the bytes a terminal sends, resizes reach the
//! host, and the exit is reported.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use rich_embed::{ExitStatus, ReplayHandle, ReplayHost, terminal_with};
use rich_intuituive::Driver;
use rich_intuituive::interact::{Button, Event, Key, Mouse, MouseKind};
use rich_intuituive::prelude::*;

/// Turn the app's loop once: results from other threads, then a frame.
fn turn(driver: &mut Driver) {
    driver.update(Duration::ZERO);
    driver.render();
    driver.update(Duration::ZERO);
    driver.render();
}

fn key(driver: &mut Driver, name: &str) {
    driver.event(Event::Key(Key::parse(name).unwrap()));
    turn(driver);
}

fn rows(driver: &Driver) -> Vec<String> {
    driver
        .screen()
        .plain()
        .iter()
        .map(|row| row.trim_end().to_string())
        .collect()
}

/// An app with one pane over `host`, `width` x `height`.
fn pane(host: ReplayHost, width: u16, height: u16) -> (Driver, ReplayHandle) {
    let handle = host.handle();
    let app = App::new(move || terminal_with(host).node());
    let mut driver = app.driver(width, height);
    turn(&mut driver);
    (driver, handle)
}

#[test]
fn output_draws_in_the_pane() {
    let host = ReplayHost::new().output("hello\r\n\x1b[1;32mworld\x1b[0m 漢字!");
    let (mut driver, handle) = pane(host, 20, 4);
    assert_eq!(handle.started(), Some((20, 4)));
    let screen = rows(&driver);
    assert_eq!(screen[0], "hello");
    assert_eq!(screen[1], "world 漢字!");
    // The program's colours come through.
    let cell = driver.screen().cell(0, 1);
    let style = driver.screen().style(cell.style).unwrap();
    assert_eq!(style.color(), Some(&rich::Color::from_ansi(2)));

    // Output that comes later, from another thread, wakes the app.
    let feeder = handle.clone();
    std::thread::spawn(move || feeder.feed("\r\nlater"))
        .join()
        .unwrap();
    turn(&mut driver);
    assert_eq!(rows(&driver)[2], "later");
}

#[test]
fn keys_and_pastes_reach_the_program_as_terminal_bytes() {
    let (mut driver, handle) = pane(ReplayHost::new(), 20, 4);
    for name in ["l", "s", "enter", "up", "ctrl+c", "tab", "alt+b", "f5"] {
        key(&mut driver, name);
    }
    assert_eq!(
        handle.take_written(),
        b"ls\r\x1b[A\x03\t\x1bb\x1b[15~".to_vec()
    );
    // A program that turned on application cursor keys and bracketed
    // paste gets those.
    handle.feed("\x1b[?1h\x1b[?2004h");
    turn(&mut driver);
    key(&mut driver, "up");
    driver.event(Event::Paste("a\nb".into()));
    turn(&mut driver);
    assert_eq!(
        handle.take_written(),
        b"\x1bOA\x1b[200~a\nb\x1b[201~".to_vec()
    );
}

#[test]
fn the_mouse_reaches_a_program_that_asked_for_it() {
    let (mut driver, handle) = pane(ReplayHost::new(), 20, 4);
    // Not asked for: nothing is sent (the press is left to the app, whose
    // selection may take it).
    driver.event(Event::Mouse(Mouse::new(
        MouseKind::Down(Button::Left),
        3,
        1,
    )));
    driver.event(Event::Mouse(Mouse::new(MouseKind::Up(Button::Left), 3, 1)));
    turn(&mut driver);
    assert!(handle.take_written().is_empty());
    // SGR reports of presses and releases.
    handle.feed("\x1b[?1000h\x1b[?1006h");
    turn(&mut driver);
    driver.event(Event::Mouse(Mouse::new(
        MouseKind::Down(Button::Left),
        3,
        1,
    )));
    driver.event(Event::Mouse(Mouse::new(MouseKind::Up(Button::Left), 3, 1)));
    turn(&mut driver);
    assert_eq!(handle.take_written(), b"\x1b[<0;4;2M\x1b[<0;4;2m".to_vec());
}

#[test]
fn a_resize_reaches_the_host() {
    let host = ReplayHost::new().output("x");
    let handle = host.handle();
    let app = App::new(move || row([terminal_with(host).node(), label("side").fixed(4)]));
    let mut driver = app.driver(24, 5);
    turn(&mut driver);
    assert_eq!(handle.started(), Some((20, 5)));
    driver.event(Event::Resize {
        columns: 34,
        rows: 8,
    });
    turn(&mut driver);
    assert_eq!(handle.sizes(), vec![(30, 8)]);
    assert_eq!(rows(&driver)[0], "x                             side");
}

#[test]
fn the_exit_is_a_signal_and_a_callback() {
    let host = ReplayHost::new()
        .output("bye")
        .exit(ExitStatus::with_code(3));
    let handle = host.handle();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let app = App::new(move || {
        let pane = terminal_with(host).on_exit(move |status, _| {
            log.borrow_mut().push(status.code());
        });
        let status = pane.status();
        column([
            pane.node(),
            text(move || match status.get() {
                Some(status) => format!("{status}"),
                None => "running".into(),
            })
            .fixed(1),
        ])
    });
    let mut driver = app.driver(30, 4);
    turn(&mut driver);
    let screen = rows(&driver);
    assert_eq!(screen[0], "bye");
    assert_eq!(screen[3], "exited with code 3");
    assert_eq!(*seen.borrow(), vec![3]);
    // After the exit, keys are no longer sent.
    key(&mut driver, "x");
    assert!(handle.written().is_empty());
}

#[test]
fn the_view_scrolls_back() {
    let lines: String = (1..=10).map(|n| format!("line {n}\r\n")).collect();
    let (mut driver, handle) = pane(ReplayHost::new().output(lines), 12, 3);
    assert_eq!(rows(&driver)[0], "line 9");
    key(&mut driver, "shift+pageup");
    assert!(
        rows(&driver)[0].starts_with("line 6"),
        "{:?}",
        rows(&driver)
    );
    // The wheel scrolls back down; nothing is sent to the program.
    driver.event(Event::Mouse(Mouse::new(MouseKind::ScrollDown, 0, 0)));
    turn(&mut driver);
    assert_eq!(rows(&driver)[0], "line 9");
    assert!(handle.written().is_empty());
}

#[test]
fn released_keys_go_to_the_app_and_the_program_ends_with_its_pane() {
    let host = ReplayHost::new().output("x");
    let handle = host.handle();
    let app = App::new(move || {
        let panes = signal(vec![1]);
        let host = RefCell::new(Some(host));
        column([
            each(
                move || panes.get(),
                move |_| match host.borrow_mut().take() {
                    Some(host) => terminal_with(host).release_keys("f10").node(),
                    None => label("again"),
                },
            ),
            label("app").fixed(1),
        ])
        .on_key("f10", move |_| panes.set(Vec::new()))
    });
    let mut driver = app.driver(12, 3);
    turn(&mut driver);
    assert_eq!(rows(&driver)[0], "x");
    key(&mut driver, "f10");
    assert!(handle.written().is_empty());
    assert_eq!(rows(&driver)[0], "");
    assert!(handle.killed());
}

/// A host whose program cannot start.
struct Missing;

impl rich_embed::PtyHost for Missing {
    fn start(&mut self, _: u16, _: u16) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no such program",
        ))
    }
    fn write(&mut self, _: &[u8]) -> std::io::Result<()> {
        Ok(())
    }
    fn resize(&mut self, _: u16, _: u16) -> std::io::Result<()> {
        Ok(())
    }
    fn read(&mut self) -> Vec<u8> {
        Vec::new()
    }
    fn set_notify(&mut self, _: rich_embed::Notify) {}
    fn exit_status(&mut self) -> Option<ExitStatus> {
        None
    }
    fn kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_program_that_cannot_start_leaves_the_keys_to_the_app() {
    let app = App::new(|| {
        let quit = signal(false);
        column([terminal_with(Missing).node(), text!("quit {quit}").fixed(1)])
            .on_key("q", move |_| quit.set(true))
    });
    let mut driver = app.driver(30, 4);
    turn(&mut driver);
    key(&mut driver, "q");
    assert!(
        rows(&driver).iter().any(|r| r == "quit true"),
        "{:?}",
        rows(&driver)
    );
}

/// Untrusted output, in any bytes, and pastes of any text: the pane never
/// panics, keeps its size, and draws no control or invisible format
/// character; what reaches the program from a paste holds no Esc inside its
/// markers.
#[test]
fn any_output_and_any_paste_are_bounded_and_drawn_safely() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // Bytes biased toward escapes, controls and format characters.
    let pieces: [&[u8]; 12] = [
        b"\x1b[",
        b"\x1b]",
        b"\x1b_G",
        b"\x07",
        b"\x1b\\",
        b"\xe2\x80\xae",
        b"\xe2\x80\x8b",
        b"\xef\xbb\xbf",
        "漢".as_bytes(),
        b"\x9b",
        b"?2004h",
        b"201~",
    ];
    let host = ReplayHost::new().output("\x1b[?2004h");
    let (mut driver, handle) = pane(host, 30, 6);
    for _ in 0..300 {
        let mut chunk = Vec::new();
        for _ in 0..(next() % 24) {
            match next() % 3 {
                0 => chunk.extend_from_slice(pieces[(next() % pieces.len() as u64) as usize]),
                1 => chunk.push((next() % 256) as u8),
                _ => chunk.extend_from_slice(b"ab;1"),
            }
        }
        handle.feed(&chunk);
        let paste: String = String::from_utf8_lossy(&chunk).into_owned();
        driver.event(Event::Paste(paste));
        turn(&mut driver);
        for row in driver.screen().plain() {
            assert!(rich::cells::cell_len(&row) <= 30, "{row:?}");
            assert!(
                !row.chars().any(|c| c.is_control()
                    || matches!(c, '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')),
                "{row:?}"
            );
        }
    }
    // Every paste reached the program wrapped, with no Esc inside.
    let written = handle.take_written();
    let text = String::from_utf8_lossy(&written);
    for paste in text.split("\x1b[200~").skip(1) {
        let inner = paste.split("\x1b[201~").next().unwrap();
        assert!(!inner.contains('\x1b'), "{inner:?}");
    }
}

/// No sequence a program writes reaches the terminal the app draws on:
/// not the strings (OSC, DCS, APC, PM, SOS), not a query, 7-bit or 8-bit.
#[test]
fn no_sequence_from_the_program_reaches_the_terminal() {
    let output = concat!(
        "A\x1b]0;SECRET\x07B\x1b]8;;http://SECRET.example\x1b\\C\x1b]8;;\x1b\\",
        "D\x1b]52;c;SECRET\x07E\x1bPq#0;2;0;0;0~SECRET\x1b\\F\x1b_Ga=T,f=24;SECRET\x1b\\",
        "G\x1b]1337;File=inline=1:SECRET\x07H\x1b^SECRET\x1b\\I\x1bXSECRET\x1b\\",
        "J\x1b[6n\x1b[c\x1b[21t\x1b]11;?\x07K\u{9d}L\u{9b}M\u{90}N",
    );
    let host = ReplayHost::new().output(output);
    let handle = host.handle();
    let app = App::new(move || terminal_with(host).node());
    let mut driver = app.driver(30, 2);
    let mut drawn = String::new();
    for _ in 0..3 {
        driver.update(Duration::ZERO);
        drawn.push_str(&driver.render().unwrap_or_default());
    }
    assert_eq!(rows(&driver)[0], "ABCDEFGHIJKLMN");
    assert!(drawn.contains('A'), "{drawn:?}");
    assert!(!drawn.contains("SECRET"), "{drawn:?}");
    for start in [
        "\x1b]", "\x1bP", "\x1b_", "\x1b^", "\x1bX", "\u{9d}", "\u{9b}", "\u{90}", "\x1b[6n",
        "\x1b[c", "\x1b[21t",
    ] {
        assert!(!drawn.contains(start), "{start:?} in {drawn:?}");
    }
    // The emulator answered what it answers; the other queries got nothing.
    assert_eq!(handle.written(), b"\x1b[1;11R\x1b[?62c");
}
