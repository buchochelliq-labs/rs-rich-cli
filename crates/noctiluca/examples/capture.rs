//! Save Chrome's snapshot and accessibility tree of fixture pages for the
//! model's browserless tests: `cargo run -p noctiluca --example capture --
//! OUT_DIR PAGE.html ...` (the browser from `RICH_EMBED_CHROME`, else
//! found; run as a normal user). Each page is saved as `OUT_DIR/NAME.json`,
//! `{"dom": …, "ax": …}`. With `--cost`, prints instead what each reading
//! costs: the median of five snapshots and five AX trees, and their sizes.
//! `--columns N` lays the pages out N cells wide (100 by default);
//! `CAPTURE_SCROLL=PX` in the environment saves them scrolled that far.
//! A page may be an `http(s)://` address too (a real site's snapshot, to
//! work on its layout offline): `--wait SECS` then gives its scripts time,
//! and the file is named after `NAME=` before the address
//! (`news=https://news.example/`), else after its host.
//! `--frames OUT_DIR PAGE.html` records instead the frames of the page's
//! first video as Chrome paints them, cut to its box:
//! `OUT_DIR/STEM-NN.jpg`, STEM the video file's name without its
//! extension, eight a second over its whole length, each seeked to while
//! paused (a playing video's screencast frames come when Chrome paints,
//! not on a clock). The scripted engine plays them for a video with that
//! source in the docs' tapes, each at its time.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use noctiluca::__private::engine::{Engine, TabId};
use noctiluca::__private::url::file_url;
use noctiluca::cdp::{ChromeBackend, ChromeOptions};
use serde_json::json;

fn median(mut times: Vec<Duration>) -> f64 {
    times.sort();
    times[times.len() / 2].as_secs_f64() * 1000.0
}

/// Recorded frames a second.
const RATE: f64 = 8.0;

/// Record the first video's frames of `page` into `out`.
fn frames(out: &std::path::Path, page: &std::path::Path) -> std::io::Result<()> {
    use noctiluca::__private::engine::{MediaOp, PageAction};
    use noctiluca::model::{MediaKind, Revisions, build};
    let mut engine = ChromeBackend::start(chrome_options(100))?;
    engine.open(TabId(0), &file_url(page)?)?;
    let start = Instant::now();
    let video = loop {
        std::thread::sleep(Duration::from_millis(200));
        if let Ok(snapshot) = engine.snapshot(TabId(0)) {
            let model = build(&snapshot, &mut Revisions::new());
            if let Some(v) = model.media.iter().find(|m| m.kind == MediaKind::Video)
                && engine
                    .playback(TabId(0), v.node)
                    .is_ok_and(|p| p.ready >= 2)
            {
                break v.clone();
            }
        }
        if start.elapsed() > Duration::from_secs(30) {
            return Err(std::io::Error::other("no video ready"));
        }
    };
    let stem = video
        .src
        .rsplit('/')
        .next()
        .and_then(|name| name.split('.').next())
        .unwrap_or("video")
        .to_string();
    // The picture alone: no native controls over it, as a paused video
    // with `controls` would show.
    noctiluca::__private::devtools(&engine).call(
        "Runtime.evaluate",
        json!({"expression": "document.querySelectorAll('video').forEach(v => v.controls = false)"}),
        Duration::from_secs(30),
    )?;
    engine.set_screencast(TabId(0), true)?;
    std::fs::create_dir_all(out)?;
    let length = engine
        .playback(TabId(0), video.node)?
        .duration
        .unwrap_or(5.0);
    let count = (length * RATE).round() as usize;
    let mut latest = None;
    let mut saved = 0;
    for k in 0..count {
        // Seek, paused, to the frame's time, and wait until Chrome is there.
        let at = k as f64 / RATE;
        let now = engine.playback(TabId(0), video.node)?.time;
        // (A seek, even to where it is, also takes down the poster.)
        engine.act(
            TabId(0),
            &PageAction::Media {
                node: video.node,
                op: MediaOp::Seek(at - now),
            },
        )?;
        let asked = Instant::now();
        while (engine.playback(TabId(0), video.node)?.time - at).abs() > 0.005 {
            if asked.elapsed() > Duration::from_secs(10) {
                return Err(std::io::Error::other(format!("no seek to {at}")));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // The frames Chrome paints after the seek: the last, once they
        // stop.
        let mut fresh = false;
        let mut quiet = Instant::now();
        while asked.elapsed() < Duration::from_secs(10) {
            if let Some(frame) = engine.screencast_frame(TabId(0)) {
                latest = Some(frame);
                fresh = true;
                quiet = Instant::now();
            } else if fresh && quiet.elapsed() > Duration::from_millis(300) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let Some(frame) = latest.as_ref().filter(|_| fresh) else {
            return Err(std::io::Error::other(format!("no frame at {at}")));
        };
        let r = video.rect;
        let cut = frame
            .crop(r.x, r.y, r.width, r.height)
            .ok_or_else(|| std::io::Error::other("the video is out of the frame"))?;
        let image = image::RgbImage::from_raw(cut.width(), cut.height(), cut.into_rgb())
            .ok_or_else(|| std::io::Error::other("a frame of the wrong size"))?;
        // A box at a fractional pixel takes in the pixel it starts in, and
        // so a row or column of the page past it: the video's own size.
        let (w, h) = (r.width.round() as u32, r.height.round() as u32);
        let image = image::imageops::crop_imm(&image, 0, 0, w, h).to_image();
        let path = out.join(format!("{stem}-{k:02}.jpg"));
        let mut file = std::fs::File::create(&path)?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 75)
            .encode_image(&image)
            .map_err(std::io::Error::other)?;
        saved += 1;
    }
    println!("{saved} frames of {stem} in {}", out.display());
    Ok(())
}

fn main() -> std::io::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--frames") {
        return frames(&PathBuf::from(&args[1]), &PathBuf::from(&args[2]));
    }
    let cost = args.first().is_some_and(|a| a == "--cost");
    if cost {
        args.remove(0);
    }
    let mut columns = 100;
    if args.first().is_some_and(|a| a == "--columns") {
        args.remove(0);
        columns = args.remove(0).parse().unwrap_or(100);
    }
    let mut wait = Duration::from_millis(300);
    if args.first().is_some_and(|a| a == "--wait") {
        args.remove(0);
        wait = Duration::from_secs_f64(args.remove(0).parse().unwrap_or(0.3));
    }
    let out = PathBuf::from(if cost {
        ".".to_string()
    } else {
        args.remove(0)
    });
    let mut engine = ChromeBackend::start(chrome_options(columns))?;
    if cost {
        println!(
            "page | snapshot ms | DOM nodes | layout boxes | snapshot KiB | AX ms | AX nodes | AX KiB"
        );
    }
    for page in args {
        // `NAME=https://…`, `https://…` or a file.
        let (named, address) = match page.split_once('=') {
            Some((name, rest)) if rest.starts_with("http") && !name.contains('/') => {
                (Some(name.to_string()), rest.to_string())
            }
            _ => (None, page.clone()),
        };
        let remote = address.starts_with("http://") || address.starts_with("https://");
        let page = PathBuf::from(&address);
        let url = if remote {
            address.clone()
        } else {
            file_url(&page)?
        };
        engine.open(TabId(0), &url)?;
        let start = Instant::now();
        let snapshot = loop {
            if let Ok(snapshot) = engine.snapshot(TabId(0)) {
                let strings = &snapshot.dom["strings"];
                let at = snapshot.dom["documents"][0]["documentURL"]
                    .as_u64()
                    .unwrap_or(0);
                // A real site may redirect: any document but the blank one.
                let there = if remote {
                    strings[at as usize]
                        .as_str()
                        .is_some_and(|s| s.starts_with("http"))
                } else {
                    strings[at as usize] == url.as_str()
                };
                // (One that never stops loading, a stream, is read anyway.)
                let patient = remote && start.elapsed() > Duration::from_secs(25);
                if (!engine.state(TabId(0)).loading || patient) && there {
                    break snapshot;
                }
            }
            if start.elapsed() > Duration::from_secs(60) {
                return Err(std::io::Error::other(format!("{url} did not load")));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        // Let the page's own script finish.
        std::thread::sleep(wait);
        // `CAPTURE_SCROLL=PX` saves the page scrolled that far, as a reading
        // taken while the user is down the page sees it (stuck sticky boxes).
        if let Some(px) = std::env::var("CAPTURE_SCROLL")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
        {
            engine.act(
                TabId(0),
                &noctiluca::__private::engine::PageAction::ScrollTo(px),
            )?;
            std::thread::sleep(Duration::from_millis(1500));
        }
        let name = named.unwrap_or_else(|| {
            if remote {
                noctiluca::__private::url::host(&url).unwrap_or_else(|| "page".into())
            } else {
                page.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string()
            }
        });
        if !cost {
            let snapshot = engine.snapshot(TabId(0))?;
            let all = json!({"dom": snapshot.dom, "ax": snapshot.ax});
            std::fs::write(out.join(format!("{name}.json")), all.to_string())?;
            continue;
        }
        let (mut snap, mut ax) = (Vec::new(), Vec::new());
        let devtools = noctiluca::__private::devtools(&engine).clone();
        let mut last = snapshot;
        for _ in 0..5 {
            let start = Instant::now();
            last.dom = devtools.call(
                "DOMSnapshot.captureSnapshot",
                json!({"computedStyles": noctiluca::cdp::SNAPSHOT_STYLES,
                       "includeDOMRects": true, "includePaintOrder": true}),
                Duration::from_secs(30),
            )?;
            snap.push(start.elapsed());
            let start = Instant::now();
            last.ax = devtools.call(
                "Accessibility.getFullAXTree",
                json!({}),
                Duration::from_secs(30),
            )?;
            ax.push(start.elapsed());
        }
        let count = |v: &serde_json::Value| v.as_array().map_or(0, Vec::len);
        let document = &last.dom["documents"][0];
        println!(
            "{name} | {:.1} | {} | {} | {} | {:.1} | {} | {}",
            median(snap),
            count(&document["nodes"]["parentIndex"]),
            count(&document["layout"]["nodeIndex"]),
            last.dom.to_string().len() / 1024,
            median(ax),
            count(&last.ax["nodes"]),
            last.ax.to_string().len() / 1024,
        );
    }
    Ok(())
}

/// Chrome at `columns` x 40 cells: the one `RICH_EMBED_CHROME` names, else
/// the one found.
fn chrome_options(columns: u16) -> ChromeOptions {
    let options = ChromeOptions::new(columns, 40);
    match std::env::var_os("RICH_EMBED_CHROME") {
        Some(binary) => options.binary(PathBuf::from(binary)),
        None => options,
    }
}
