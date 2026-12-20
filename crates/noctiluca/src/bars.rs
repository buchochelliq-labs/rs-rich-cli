//! The header and the status bar, in the theme's roles (no colour is
//! written here):
//!
//! - the header's first row, the tab strip: the browser's mark and the
//!   page's title as the tab in front; its second row the address row:
//!   back, forward and reload, the address, and at the right edge a quiet
//!   chip with the view and how pictures reach the terminal;
//! - the status bar's first row: a message, else the view, the media
//!   state (`media PLAYING 0:03 / 0:05`), the row in view and the sound;
//!   its second row the main keys, as key hints (the key in the theme's
//!   `key_hints.key`, what it does in `key_hints.desc`).
//!
//! Each row is an intuiTUIve `text` node over the app's signals, so it
//! follows the page, the view and the media as they change. The mouse
//! uses them as a toolbar: `◀` `▶` `↻` in the address row go back,
//! forward and reload, the rest of that row edits the address, and each
//! key in the status bar's second row runs its action.

use rich_intuituive::prelude::*;

use rich::cells::cell_len;

use crate::actions::keys_label;
use crate::app::{Browser, current_media, run};
use crate::clean::{markup, truncate};
use crate::config::Images;
use crate::engine::Playback;

/// The chrome's rows: a surface, a step off the page.
const BAR: &str = "elevation.surface";
/// Between the parts of a row.
const DOT: &str = " [key_hints.separator]·[/] ";

/// How the view's pictures reach the terminal, as the header says it:
/// the protocol in use (`auto` resolved to what the terminal speaks), or
/// `NO PICTURES`.
pub fn pixels_name(images: Images, pixels: rich_intuituive::Pixels) -> String {
    match images {
        Images::None => "NO PICTURES".into(),
        _ => pixels.name().to_uppercase(),
    }
}

/// [`pixels_name`], and why when the terminal was asked and pictures
/// stepped down to cells: `CELLS (xterm answered no graphics query)`.
fn pixels_shown(b: Browser) -> String {
    let name = pixels_name(b.images.get(), b.pixels.get());
    let why = b.graphics_why.get();
    if why.is_empty() || b.pixels.get() != rich_intuituive::Pixels::Cells {
        return name;
    }
    format!("{name} ({})", truncate(&why, 56))
}

/// The media state as the status bar says it: `media PLAYING 0:03 / 0:05`,
/// with `muted` when it is.
pub fn media_state(playback: &Playback) -> String {
    media_state_shown(playback, false)
}

/// [`media_state`], saying `STALLED` instead of `PLAYING` when the
/// picture stopped following the video (`stalled`): its frames stopped.
pub(crate) fn media_state_shown(playback: &Playback, stalled: bool) -> String {
    let label = match playback.label() {
        "PLAYING" if stalled => "STALLED",
        label => label,
    };
    let time = format!("{} / {}", clock(playback.time), playback.length());
    let muted = if playback.muted { " muted" } else { "" };
    format!("media {label} {time}{muted}")
}

/// Seconds as `m:ss`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The address row's buttons, `◀ ▶ ↻`: each one's column, and the action
/// it runs.
const BUTTONS: [(usize, &str); 3] = [(1, "back"), (3, "forward"), (5, "reload")];

/// The action of the address row's button at `column`, if one is there.
pub fn header_button(column: usize) -> Option<&'static str> {
    BUTTONS
        .iter()
        .find(|(at, _)| column == *at)
        .map(|(_, id)| *id)
}

/// The chip at the address row's right edge, as plain text: the view and
/// how its pictures reach the terminal.
fn mode_chip(b: Browser) -> String {
    let view = b.view.get().name().to_uppercase();
    let pixels = pixels_shown(b);
    format!(" {view} + {pixels} ")
}

/// The header: two rows, the tab strip and the address row.
pub fn header(b: Browser) -> Node {
    let tabs = text(move || {
        let title = b
            .page
            .with(|p| p.as_ref().map(|p| p.title.clone()))
            .unwrap_or_default();
        let title = match title.trim() {
            "" => "Noctiluca".to_string(),
            title => truncate(title, 80),
        };
        format!(" [primary]◐[/] [tabs.selected] {} [/]", markup(&title))
    })
    .no_wrap()
    .style(BAR)
    .fixed(1)
    .name("header");
    let address = text(move || {
        let state = b.state.get();
        let back = if state.can_go_back {
            "◀"
        } else {
            "[control.disabled]◀[/]"
        };
        let forward = if state.can_go_forward {
            "▶"
        } else {
            "[control.disabled]▶[/]"
        };
        let loading = if state.loading {
            " [warning]…[/]"
        } else {
            ""
        };
        let url = b
            .page
            .with(|p| p.as_ref().map(|p| p.url.clone()))
            .unwrap_or_default();
        // The chip keeps the right edge; the address has what is left.
        let chip = mode_chip(b);
        let width = usize::from(rich_intuituive::viewport().get().0);
        let before = 8 + usize::from(state.loading) * 2;
        let room = width.saturating_sub(before + cell_len(&chip) + 2);
        let url = truncate(&url, room.min(200));
        let pad = room.saturating_sub(cell_len(&url)) + 1;
        format!(
            " {back} {forward} ↻{loading}  {}{}[chip][muted] {} [/][/] ",
            markup(&url),
            " ".repeat(pad),
            markup(chip.trim())
        )
    })
    .no_wrap()
    .style(BAR)
    .fixed(1)
    // A click on a button runs it; elsewhere it edits the address, as
    // Ctrl+L does.
    .on_click_at(move |cx, column, _| {
        run(
            b,
            header_button(usize::from(column)).unwrap_or("address"),
            cx,
        );
        true
    })
    .name("address");
    column([tabs, address]).fixed(2)
}

/// The status bar: two rows.
pub fn status(b: Browser) -> Node {
    let keys_for = move |id: &str| b.keymap.with(|k| keys_label(k, id));
    let state = text(move || {
        if let Some(hints) = b.hints.get() {
            let what = if b.agent_pick.get() {
                "send to agent: type a label"
            } else {
                "type a label"
            };
            return format!(
                " [hint] hints [/] {what}: {}  [muted]Esc cancels[/]",
                markup(&hints.typed)
            );
        }
        let message = b.message.get();
        if !message.is_empty() {
            return format!(" {message}");
        }
        if let Some(find) = b.find.get() {
            return format!(
                " find: {}  [muted]{} next · {} previous[/]",
                markup(&find),
                markup(&keys_for("find.next")),
                markup(&keys_for("find.previous"))
            );
        }
        if b.view.get() == crate::config::View::Pixels {
            let mut parts = vec![crate::pixel_view::status(b)];
            if let Some((node, playback)) = current_media(b) {
                let stalled = crate::app::picture_stalled(b, node);
                parts.push(markup(&media_state_shown(&playback, stalled)));
            }
            return format!(" {}", parts.join(" | "));
        }
        let mut parts = vec![b.view.get().name().to_string()];
        // A page with an article says the reader has it, quietly: one key.
        if b.view.get() == crate::config::View::Projection
            && b.page
                .with(|p| p.as_ref().is_some_and(|p| p.article.is_some()))
        {
            parts.push(format!(
                "[muted]article: {} reads it[/]",
                markup(&keys_for("reader"))
            ));
        }
        // `--ssh`: where the network goes, and a dropped tunnel.
        if let Some(tunnel) = b.tunnel.get() {
            parts.push(tunnel);
        }
        // A page with more than the model reads says so.
        if b.page.with(|p| p.as_ref().is_some_and(|p| p.truncated)) {
            parts.push("[warning]page cut: too long to read whole[/]".into());
        }
        if let Some((node, playback)) = current_media(b) {
            let stalled = crate::app::picture_stalled(b, node);
            parts.push(markup(&media_state_shown(&playback, stalled)));
            if !b.config.with(|c| c.audio) {
                // Off by default only over SSH, where it would play on the
                // far machine; else the user muted it.
                parts.push(sound_off(crate::pictures::over_ssh()).into());
            }
        }
        let rows = b.layout.with(|l| l.lines.len());
        let row = b.scroll.get() + 1;
        parts.push(format!("row {row}/{}", rows.max(1)));
        format!(" {}", parts.join(DOT))
    })
    .no_wrap()
    .style(BAR)
    .fixed(1)
    .name("status");
    let keys = text(move || {
        // Each part is its key, then what it does.
        let parts: Vec<String> = key_parts(b)
            .into_iter()
            .map(|(keys, what, _)| {
                format!(
                    "[key_hints.key]{}[/] [key_hints.desc]{what}[/]",
                    markup(&keys)
                )
            })
            .collect();
        format!(" {}", parts.join(DOT))
    })
    .no_wrap()
    .fixed(1)
    // A click on a key runs its action.
    .on_click_at(move |cx, column, _| {
        key_at(b, usize::from(column)).is_some_and(|id| {
            b.message.set(String::new());
            run(b, id, cx);
            true
        })
    })
    .name("keys");
    column([state, keys]).fixed(2)
}

/// The status bar's keys, as it shows them: each one's keys, what it
/// does, and the action it runs when clicked. The seek pair runs the
/// forward seek.
fn key_parts(b: Browser) -> Vec<KeyPart> {
    let keys_for = move |id: &str| b.keymap.with(|k| keys_label(k, id));
    // The start page has its own: what opens a page, and its mascot.
    if b.start.get() {
        let mut parts: Vec<_> = crate::start::KEYS
            .iter()
            .map(|(id, what)| (keys_for(id), *what, *id))
            .filter(|(keys, _, _)| !keys.is_empty())
            .collect();
        parts.push(("Tab".to_string(), "the lanternfish", ""));
        // Too narrow for them all: whole keys go, opening and quitting last.
        let width = usize::from(b.viewport.get().0);
        for id in ["", "about", "actions", "bookmarks"] {
            if key_cells(&parts) <= width {
                break;
            }
            parts.retain(|(_, _, part)| *part != id);
        }
        return parts;
    }
    let mut parts = vec![
        (keys_for("actions"), "actions", "actions"),
        (keys_for("hints"), "hints", "hints"),
        (keys_for("open"), "open", "open"),
        (keys_for("reader"), "reader", "reader"),
    ];
    if current_media(b).is_some() {
        parts.push((
            keys_for("media.play_pause"),
            "play/pause",
            "media.play_pause",
        ));
        parts.push((
            format!(
                "{}/{}",
                keys_for("media.seek_back"),
                keys_for("media.seek_forward")
            ),
            "seek",
            "media.seek_forward",
        ));
        parts.push((keys_for("media.mute"), "mute", "media.mute"));
        parts.push((keys_for("media.theatre"), "theatre", "media.theatre"));
    }
    parts.push((keys_for("quit"), "quit", "quit"));
    fit_keys(parts, usize::from(b.viewport.get().0))
}

/// A key of the row: its keys, what it does, and the action it runs.
type KeyPart = (String, &'static str, &'static str);

/// The cells a row of `parts` takes: a space, then the parts ` · ` apart.
fn key_cells(parts: &[KeyPart]) -> usize {
    1 + parts
        .iter()
        .map(|(keys, what, _)| cell_len(keys) + 1 + cell_len(what))
        .sum::<usize>()
        + 3 * parts.len().saturating_sub(1)
}

/// The actions whose keys leave the row first when it is too narrow for
/// them all, the first to go first. The actions list and quit always
/// stay.
const KEYS_TO_DROP: [&str; 7] = [
    "media.theatre",
    "media.mute",
    "media.seek_forward",
    "reader",
    "open",
    "media.play_pause",
    "hints",
];

/// The keys of `parts` that fit a row `width` cells wide (a space, then
/// the parts joined by ` · `): whole parts are dropped, in
/// [`KEYS_TO_DROP`]'s order, until the rest fit, so none is cut.
fn fit_keys(mut parts: Vec<KeyPart>, width: usize) -> Vec<KeyPart> {
    for id in KEYS_TO_DROP {
        if key_cells(&parts) <= width {
            break;
        }
        parts.retain(|(_, _, part)| *part != id);
    }
    parts
}

/// The action of the key at `column` of the status bar's second row.
fn key_at(b: Browser, column: usize) -> Option<&'static str> {
    // After the leading space, the parts joined by " · ".
    let mut at = 1;
    key_parts(b).into_iter().find_map(|(keys, what, id)| {
        let width = cell_len(&keys) + 1 + cell_len(what);
        let hit = (at..at + width).contains(&column);
        at += width + 3;
        // (A key with no action of its own, `Tab`, takes no click.)
        (hit && !id.is_empty()).then_some(id)
    })
}

/// The status line's word for pages kept quiet: over SSH (`far`) by
/// default, which `--audio` turns on; else muted (`--mute`, or an app's
/// config that leaves sound off).
pub(crate) fn sound_off(far: bool) -> &'static str {
    if far {
        "sound off over SSH (--audio)"
    } else {
        "sound off"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_keys_too_wide_drops_whole_keys_and_keeps_actions_and_quit() {
        let all: Vec<KeyPart> = [
            ("f1 actions", "actions"),
            ("f hints", "hints"),
            ("o open", "open"),
            ("r reader", "reader"),
            ("space play/pause", "media.play_pause"),
            ("alt+left/alt+right seek", "media.seek_forward"),
            ("alt+m mute", "media.mute"),
            ("F theatre", "media.theatre"),
            ("q quit", "quit"),
        ]
        .into_iter()
        .map(|(text, id): (&'static str, &'static str)| {
            let (keys, what) = text.rsplit_once(' ').unwrap();
            (keys.to_string(), what, id)
        })
        .collect();
        let row = |width: usize| {
            let parts: Vec<String> = fit_keys(all.clone(), width)
                .into_iter()
                .map(|(keys, what, _)| format!("{keys} {what}"))
                .collect();
            format!(" {}", parts.join(" | "))
        };
        // Wide enough: all of them.
        assert_eq!(
            row(120),
            " f1 actions | f hints | o open | r reader | space play/pause | \
             alt+left/alt+right seek | alt+m mute | F theatre | q quit"
        );
        // At 110 columns the theatre key goes, whole; at 100, mute too;
        // at 80, the seek pair.
        assert_eq!(
            row(110),
            " f1 actions | f hints | o open | r reader | space play/pause | \
             alt+left/alt+right seek | alt+m mute | q quit"
        );
        assert_eq!(
            row(100),
            " f1 actions | f hints | o open | r reader | space play/pause | \
             alt+left/alt+right seek | q quit"
        );
        assert_eq!(
            row(80),
            " f1 actions | f hints | o open | r reader | space play/pause | q quit"
        );
        // No width cuts a key: each row ends with quit, whole, and fits.
        for width in 22..=130 {
            let row = row(width);
            assert!(row.ends_with("q quit"), "{width}: {row:?}");
            assert!(row.starts_with(" f1 actions"), "{width}: {row:?}");
            assert!(cell_len(&row) <= width, "{width}: {row:?}");
        }
        // Narrower than the two that always stay: those two, uncut.
        assert_eq!(row(10), " f1 actions | q quit");
    }

    #[test]
    fn the_status_says_why_sound_is_off() {
        assert_eq!(sound_off(true), "sound off over SSH (--audio)");
        assert_eq!(sound_off(false), "sound off");
    }

    #[test]
    fn the_media_state_says_what_the_element_does() {
        let mut p = Playback {
            paused: false,
            volume: 1.0,
            time: 3.4,
            duration: Some(5.0),
            ready: 4,
            ..Playback::default()
        };
        assert_eq!(media_state(&p), "media PLAYING 0:03 / 0:05");
        p.paused = true;
        p.muted = true;
        assert_eq!(media_state(&p), "media PAUSED 0:03 / 0:05 muted");
        p.paused = false;
        p.muted = false;
        p.ready = 2;
        p.duration = None;
        assert_eq!(media_state(&p), "media BUFFERING 0:03 / --:--");
        p.live = true;
        assert_eq!(media_state(&p), "media BUFFERING 0:03 / live");
        p.ended = true;
        assert!(media_state(&p).starts_with("media ENDED"));
        // Playing, but its picture stopped: not said to play.
        let p = Playback {
            ready: 4,
            ..Playback::default()
        };
        assert!(media_state_shown(&p, true).starts_with("media STALLED"));
        assert!(media_state_shown(&p, false).starts_with("media PLAYING"));
    }
}
