//! The header and the status bar, in the theme's roles (no colour is
//! written here):
//!
//! - the header's first row, the tab strip: the browser's mark and the
//!   tabs, the one in front drawn as the theme draws a selection (with
//!   one tab, the page's title alone, the same way); its second row the address row:
//!   back, forward and reload, the address, and at the right edge a quiet
//!   chip with the view and how pictures reach the terminal;
//! - the status bar's first row: a message, else the view, the media
//!   state once it has played (`media PLAYING 0:03 / 0:05`), the row in
//!   view and the sound;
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
use crate::engine::{NodeId, Playback};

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

/// The media the status row names: the media keys' (as
/// [`current_media`] picks it) once it plays or has played (its time is
/// past its start, or it ended), or the user worked it or focused it. A
/// video on the page nobody started is not news, and is not named; its
/// keys are in the key row all the same.
fn named_media(b: Browser) -> Option<(NodeId, Playback)> {
    let (node, playback) = current_media(b)?;
    let started = !playback.paused || playback.time > 0.0 || playback.ended;
    let used = b.media_target.get() == Some(node)
        || b.pixel_focus
            .with(|focus| focus.as_ref().is_some_and(|(at, _)| *at == node));
    (started || used).then_some((node, playback))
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

/// The widest a tab's name is in the strip.
const TAB_NAME_CELLS: usize = 24;

/// The tabs `names` as a strip `width` cells wide, as markup: each tab
/// its number and its name. The one in front (`active`) is drawn as the
/// theme draws a selection: on the `selection` ground, under the bar at
/// its left edge, with a cell of that ground after its name. The others
/// are in the theme's `muted`, the lines between them in its `border`: no
/// colour is named here. When they do not all fit, the tab in front and
/// as many of its neighbours as do are shown, with the count of the tabs hidden at each end (`‹3`, `2›`):
/// the strip never grows past its width, and the tab in front is always
/// in it.
pub fn tab_strip(names: &[&str], active: usize, width: usize) -> String {
    let name = |i: usize| {
        let text = names[i].trim();
        format!("{} {}", i + 1, truncate(text, TAB_NAME_CELLS))
    };
    let active = active.min(names.len().saturating_sub(1));
    let cells = |from: usize, to: usize| -> usize {
        // (Each tab, the separators between them, and the two counts.
        // The bar and the cell after the tab in front stand in a
        // separator's spaces, and are cells of their own at an end.)
        let tabs: usize = (from..to).map(|i| cell_len(&name(i))).sum();
        let ends = if from > 0 {
            cell_len(&format!("‹{from} "))
        } else {
            0
        } + if to < names.len() {
            cell_len(&format!(" {}›", names.len() - to))
        } else {
            0
        };
        tabs + 3 * (to - from).saturating_sub(1)
            + ends
            + usize::from(active == from)
            + usize::from(active + 1 == to)
    };
    // Grow from the tab in front, to its right first, then to its left.
    let (mut from, mut to) = (active, active + 1);
    loop {
        if to < names.len() && cells(from, to + 1) <= width {
            to += 1;
        } else if from > 0 && cells(from - 1, to) <= width {
            from -= 1;
        } else {
            break;
        }
    }
    // Alone and still too wide: its name is cut to the columns the
    // counts leave, and the counts go when there is no room for both.
    let alone = from + 1 == to;
    let ends = cells(from, to) - (from..to).map(|i| cell_len(&name(i))).sum::<usize>();
    let counts = !alone || width >= ends + 4;
    let mut out = String::new();
    if from > 0 && counts {
        out.push_str(&format!("[muted]‹{from}[/] "));
    }
    for i in from..to {
        if i > from {
            // (The space either side of the line is the tab in front's
            // bar, or the cell after its name, when it is next to it.)
            let before = if i == active + 1 { "" } else { " " };
            let after = if i == active { "" } else { " " };
            out.push_str(&format!("{before}[border]│[/]{after}"));
        }
        if i == active {
            let room = if !alone {
                usize::MAX
            } else if counts {
                width - ends
            } else {
                width.saturating_sub(2).max(4)
            };
            out.push_str(&format!(
                "[selection.bar]▌[/][selection]{} [/]",
                markup(&truncate(&name(i), room))
            ));
        } else {
            out.push_str(&format!("[muted]{}[/]", markup(&name(i))));
        }
    }
    if to < names.len() && counts {
        out.push_str(&format!(" [muted]{}›[/]", names.len() - to));
    }
    out
}

/// The header: two rows, the tab strip and the address row.
pub fn header(b: Browser) -> Node {
    let tabs = text(move || {
        let title = b
            .page
            .with(|p| p.as_ref().map(|p| p.title.clone()))
            .unwrap_or_default();
        // The tabs, the one in front as the theme draws a selection;
        // with one tab, its title alone, drawn the same way.
        let room = usize::from(rich_intuituive::viewport().get().0).saturating_sub(4);
        let strip = b.tabs.with(|t| {
            (t.tabs().len() > 1).then(|| {
                let names: Vec<&str> = t.tabs().iter().map(|tab| tab.name()).collect();
                tab_strip(&names, t.active(), room)
            })
        });
        let rest = match strip {
            Some(strip) => strip,
            None => {
                let title = match title.trim() {
                    "" => "Noctiluca".to_string(),
                    title => truncate(title, room.saturating_sub(2).clamp(4, 80)),
                };
                format!("[selection.bar]▌[/][selection]{} [/]", markup(&title))
            }
        };
        format!(" [primary]◐[/] {rest}")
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
            if let Some((node, playback)) = named_media(b) {
                let stalled = crate::app::picture_stalled(b, node);
                parts.push(markup(&media_state_shown(&playback, stalled)));
            }
            return format!(" {}", parts.join(" | "));
        }
        let mut parts = vec![b.view.get().name().to_string()];
        // With more than one tab, which is in front.
        let (at, tabs) = b.tabs.with(|t| (t.active() + 1, t.tabs().len()));
        if tabs > 1 {
            parts.push(format!("tab {at}/{tabs}"));
        }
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
        if let Some((node, playback)) = named_media(b) {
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
    // With more than one tab, the key to the next.
    if b.tabs.with(|t| t.tabs().len() > 1) {
        parts.push((keys_for("tab.next"), "next tab", "tab.next"));
    }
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
const KEYS_TO_DROP: [&str; 8] = [
    // (The tabs are in the header, and which is in front in the row
    // above: their key is the first the row can do without.)
    "tab.next",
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
    fn the_tab_strip_keeps_the_tab_in_front_and_counts_what_it_hides() {
        let plain = |markup: &str| rich::Text::from_markup(markup).unwrap().plain().to_string();
        let names = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"];
        // All of them fit.
        let all = plain(&tab_strip(&names, 1, 80));
        assert_eq!(all, "1 Alpha │▌2 Beta │ 3 Gamma │ 4 Delta │ 5 Epsilon");
        // The tab in front is the theme's selection under its bar; no
        // tab is in reverse video or names a colour.
        let strip = tab_strip(&names, 1, 80);
        assert!(
            strip.contains("[selection.bar]▌[/][selection]2 Beta [/]"),
            "{strip}"
        );
        assert!(
            !strip.contains("reverse") && !strip.contains("dim"),
            "{strip}"
        );
        // At an end the bar, or the cell after the name, is a cell more.
        assert_eq!(plain(&tab_strip(&names[..2], 0, 80)), "▌1 Alpha │ 2 Beta");
        assert_eq!(plain(&tab_strip(&names[..2], 1, 80)), "1 Alpha │▌2 Beta ");
        // Too narrow: the tab in front, its neighbours that fit, and the
        // count hidden at each end. Never wider than asked.
        for width in [6, 12, 20, 30, 40] {
            for active in 0..names.len() {
                let strip = plain(&tab_strip(&names, active, width));
                assert!(cell_len(&strip) <= width.max(6), "{strip:?} at {width}");
                let first = format!("{} ", active + 1);
                assert!(strip.contains(&first), "{strip:?} at {width}");
            }
        }
        let narrow = plain(&tab_strip(&names, 2, 20));
        assert!(
            narrow.starts_with('‹') && narrow.ends_with('›'),
            "{narrow:?}"
        );
        assert!(narrow.contains("3 Gamma"), "{narrow:?}");
        // A long name is cut, not the strip's width passed.
        let long = ["A very long page title that goes on and on and on", "B"];
        let strip = plain(&tab_strip(&long, 0, 30));
        assert!(cell_len(&strip) <= 30 && strip.contains('…'), "{strip:?}");
    }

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
        // With more than one tab the row has the key to the next, and
        // it is the first to go: the tabs are in the header.
        let mut tabs = all.clone();
        tabs.insert(4, ("g/t".to_string(), "next tab", "tab.next"));
        let row = |width: usize| {
            let parts: Vec<String> = fit_keys(tabs.clone(), width)
                .into_iter()
                .map(|(keys, what, _)| format!("{keys} {what}"))
                .collect();
            format!(" {}", parts.join(" | "))
        };
        assert_eq!(
            row(140),
            " f1 actions | f hints | o open | r reader | g/t next tab | space play/pause | \
             alt+left/alt+right seek | alt+m mute | F theatre | q quit"
        );
        assert_eq!(
            row(125),
            " f1 actions | f hints | o open | r reader | space play/pause | \
             alt+left/alt+right seek | alt+m mute | F theatre | q quit"
        );
        for width in 22..=140 {
            let row = row(width);
            assert!(row.ends_with("q quit"), "{width}: {row:?}");
            assert!(cell_len(&row) <= width, "{width}: {row:?}");
        }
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
