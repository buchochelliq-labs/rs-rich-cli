//! `noctiluca --dump`: a page read once and printed, for scripts and CI.
//! Every string in it comes from the model, so it is cleaned already.
//!
//! `--dump json`'s keys are a promise, written down in
//! [`docs/formats/noctiluca-dump.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/noctiluca-dump/): its `"schema"` is 1; keys may be added
//! in a minor, none removed. `--dump text` is the page's text, not its
//! layout; `--dump ax` one control per line.

use std::io;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Error;
use crate::engine::Engine;
use crate::model::{BlockKind, Check, Page};
use crate::tab::{Command, Tab, Update};

/// What `--dump` prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    /// The page's text, block by block.
    Text,
    /// Its controls, one a line: role, name, then value, state and link,
    /// tab-separated.
    Ax,
    /// The page as JSON (`"schema": 1`).
    Json,
}

/// `--dump json`'s schema number.
pub(crate) const SCHEMA: u64 = 1;

/// How long the page must stay unchanged to count as read.
const QUIET: Duration = Duration::from_millis(400);

/// Open `url` in `engine` and wait, up to `timeout`, until the page has
/// loaded and stayed unchanged for a moment; the page then.
///
/// The engine runs on a thread of its own, dropped when this returns.
///
/// # Errors
///
/// [`Error::Timeout`] when the page did not load and settle in `timeout`;
/// [`Error::Browser`] when the browser stopped, the page crashed, or the
/// address was refused.
pub fn read_page(
    engine: Box<dyn Engine>,
    url: &str,
    timeout: Duration,
) -> Result<Arc<Page>, Error> {
    let (send, updates) = mpsc::channel();
    let tab = Tab::spawn(engine, move |u| {
        let _ = send.send(u);
    });
    tab.send(Command::Open(url.to_string()));
    let start = Instant::now();
    let (mut page, mut loading, mut changed) = (None::<Arc<Page>>, true, Instant::now());
    loop {
        match updates.recv_timeout(Duration::from_millis(50)) {
            Ok(Update::Page(p)) => {
                page = Some(p);
                changed = Instant::now();
            }
            Ok(Update::State(state)) => {
                loading = state.loading;
                if let Some(error) = state.error {
                    return Err(Error::Browser(io::Error::other(crate::clean::stopped(
                        &error,
                    ))));
                }
                if state.crashed {
                    return Err(Error::Browser(io::Error::other(format!(
                        "{}.",
                        crate::clean::CRASHED
                    ))));
                }
            }
            Ok(Update::Done(_, Err(refusal))) => {
                return Err(Error::Browser(io::Error::other(refusal.to_string())));
            }
            _ => {}
        }
        if let Some(p) = &page {
            let real = p.url != "about:blank" && !p.url.is_empty();
            if real && !loading && changed.elapsed() >= QUIET {
                return Ok(p.clone());
            }
        }
        if start.elapsed() > timeout {
            return Err(Error::Timeout {
                url: crate::clean::clean(url),
            });
        }
    }
}

/// The page as `--dump` prints it.
///
/// ```
/// use noctiluca::dump::{Format, dump};
/// use noctiluca::model::Page;
///
/// let page = Page::default();
/// assert!(dump(&page, Format::Json).contains(r#""schema": 1"#));
/// ```
pub fn dump(page: &Page, how: Format) -> String {
    match how {
        Format::Text => page.text(),
        Format::Ax => page
            .controls
            .iter()
            .map(|c| {
                let mut line = format!("{}\t{}", c.role.name(), c.name);
                if let Some(v) = &c.value {
                    line.push_str(&format!("\tvalue={v}"));
                }
                if let Some(check) = c.checked {
                    line.push_str(match check {
                        Check::On => "\tchecked",
                        Check::Off => "\tunchecked",
                        Check::Mixed => "\tmixed",
                    });
                }
                if c.disabled {
                    line.push_str("\tdisabled");
                }
                if let Some(href) = &c.href {
                    line.push_str(&format!("\t{href}"));
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Format::Json => serde_json::to_string_pretty(&json_of(page)).unwrap_or_default(),
    }
}

/// The model as JSON: blocks, controls and media.
#[doc(hidden)]
pub fn json_of(page: &Page) -> Value {
    let rect = |r: &crate::engine::Rect| json!([r.x, r.y, r.width, r.height]);
    let blocks: Vec<Value> = page
        .blocks
        .iter()
        .map(|b| {
            let (kind, extra) = match &b.kind {
                BlockKind::Heading(level) => ("heading", json!({"level": level})),
                BlockKind::Paragraph => ("paragraph", json!({})),
                BlockKind::ListItem { depth, marker } => ("item", json!({"depth": depth, "marker": marker})),
                BlockKind::Code => ("code", json!({})),
                BlockKind::Table(t) => (
                    "table",
                    json!({"caption": t.caption,
                           "rows": t.rows.iter().map(|r| r.iter().map(|c| c.text()).collect::<Vec<_>>()).collect::<Vec<_>>()}),
                ),
                BlockKind::Media(i) => ("media", json!({"media": i})),
                BlockKind::Control(i) => ("control", json!({"control": i})),
                BlockKind::Indicator(i) => {
                    let n = &page.indicators[*i];
                    (
                        "indicator",
                        json!({"indicator": format!("{:?}", n.kind).to_lowercase(),
                               "label": n.label, "value": n.value, "min": n.min, "max": n.max,
                               "readout": n.readout()}),
                    )
                }
                BlockKind::Log(i) => (
                    "log",
                    json!({"log": i, "label": page.logs[*i].label,
                           "entries": page.logs[*i].entries.iter().map(|e| e.text()).collect::<Vec<_>>()}),
                ),
            };
            let mut value = json!({"kind": kind, "text": b.text(), "quote": b.quote, "rect": rect(&b.rect)});
            if let (Value::Object(v), Value::Object(e)) = (&mut value, extra) {
                v.extend(e);
            }
            value
        })
        .collect();
    let controls: Vec<Value> = page
        .controls
        .iter()
        .map(|c| {
            json!({"role": c.role.name(), "name": c.name, "value": c.value,
                   "checked": c.checked.map(|k| format!("{k:?}").to_lowercase()),
                   "disabled": c.disabled, "href": c.href, "group": c.group,
                   "options": c.options.iter().map(|o| json!({"label": o.label, "disabled": o.disabled, "selected": o.selected})).collect::<Vec<_>>(),
                   "rect": rect(&c.rect)})
        })
        .collect();
    let media: Vec<Value> = page
        .media
        .iter()
        .map(|m| {
            let mut media = json!({"kind": format!("{:?}", m.kind).to_lowercase(), "alt": m.alt, "src": m.src, "rect": rect(&m.rect)});
            // A drawing's own words (an `<svg>`'s `<text>`), when it has any.
            if !m.text.is_empty() {
                media["text"] = json!(m.text);
            }
            media
        })
        .collect();
    json!({"schema": SCHEMA, "url": page.url, "title": page.title, "truncated": page.truncated,
           "blocks": blocks, "controls": controls, "media": media})
}
