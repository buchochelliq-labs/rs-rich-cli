# Using it as a library

Noctiluca is a binary first: its promise is the `noctiluca` command line,
the files it reads and writes ([configuration](config.md)), the
[control socket protocol](../../formats/noctiluca-control.md) and
[`--dump`'s output](../../formats/noctiluca-dump.md). The `noctiluca`
crate also has a small library, for programs that start Chrome, read a
page with no UI, or embed the browser in an intuiTUIve app. Its reference
is [on docs.rs](https://docs.rs/noctiluca).

```toml
[dependencies]
noctiluca = "0.1"
```

## The pieces

| Path | What it holds |
|---|---|
| `cdp` | `ChromeBackend`, the engine over a sandboxed Chrome (through rs-rich-embed), `ChromeOptions` and `find_chrome` |
| `dump` | `read_page` (open a page and wait until it is still) and `dump` (`--dump`'s output, in a `Format`) |
| `model` | `Page`, the page as read: its address, title, text and `Control`s |
| `app` | The browser as an intuiTUIve app: `app(engine, Options)` |
| `config`, `bookmarks` | The config file, the bookmarks file, and the address bar's rules |
| `Engine` | The sealed trait the backends implement |
| `Error`, `stop_all` | What the fallible calls return; the way out |

Everything else (the tab, the layout, the adaptations, the control
socket's server, the terminal hosts) is the binary's and changes with it.
The crate's own tests reach it through a hidden `__private` module, which
is outside SemVer.

## Starting Chrome

`ChromeBackend::start(ChromeOptions::new(columns, rows))` starts Chrome,
sandboxed, with a temporary profile removed when the backend is dropped.
The options are set with setters: `binary` (else [the one
found](getting-started.md#the-chrome-it-needs)), `audio`, `profile` (a
kept profile directory; an existing one other users can enter is
refused), `no_js` and `transparent`. Downloads are refused.

It fails with `Error::NoBrowser` when no Chrome is found,
`Error::Sandbox` when it will not start as root, and `Error::Browser`
otherwise.

## Reading a page

`dump::read_page` opens an address and waits until the page has loaded
and stayed still for a moment, as `--dump` does:

```rust
use std::time::Duration;

use noctiluca::cdp::{ChromeBackend, ChromeOptions};

let engine = ChromeBackend::start(ChromeOptions::new(100, 40))?;
let page = noctiluca::dump::read_page(
    Box::new(engine),
    "https://example.com",
    Duration::from_secs(60),
)?;
println!("{}", page.text());
for link in page.find("link", "More information...") {
    println!("{:?}", link.href);
}
noctiluca::stop_all(Duration::from_secs(5));
```

A `Page` is a read view: its `url`, `title`, `truncated` (it had more than
Noctiluca keeps), `text()`, `controls()` and `find(role, name)`. Each
`Control` has its `role()` (ARIA's name: `link`, `button`, `textbox`, …),
`name`, `value`, `checked`, `disabled`, `href` and `options`. Every
string in it is cleaned already: no control character and no invisible
format character. Pages are built by Noctiluca, not by hand.

`noctiluca::dump::dump(&page, Format::Json)` prints it as `--dump json`
does ([the format](../../formats/noctiluca-dump.md)).

## The address bar's rules

`Config` reads the config file ([the format](config.md)), and
`destination` is the address bar:

```rust
use noctiluca::config::{Config, Destination};

let config = Config::parse(
    r#"
[shortcuts]
wiki = "https://en.wikipedia.org/w/index.php?search={}"
"#,
)?;
assert!(config.warnings().is_empty());
assert_eq!(
    config.destination("wiki sea sparkle", "about:blank", &[]),
    Destination::Keyword("https://en.wikipedia.org/w/index.php?search=sea+sparkle".into())
);
```

`Config::load` reads `config.toml` from its usual place, or a path.
Anything it does not understand is a warning (`config.warnings()`), never
an error; text that is not TOML is `Error::Config`, with its line.
`Bookmarks::load` reads `bookmarks.toml`; its `items()` go to
`destination` for their keywords.

## The browser as an app

`app::app(engine, Options::default().config(config).url(address))`
returns the whole browser as an intuiTUIve `App`. Call `.run()` on it, or
drive it headless in a test with intuiTUIve's `Driver`
(`app.driver(columns, rows)`).

## The way out

A `ChromeBackend` owns its Chrome: dropping it ends the browser and
removes its temporary profile, on a short-lived thread that can outlive
the drop: a program that drops one and exits at once calls `stop_all`
first, or the folder can stay. `read_page` and the app run the engine on a
thread of their own, which drops it when it ends. While the app runs,
SIGTERM, SIGHUP and SIGQUIT stop its tab and end its browser before the
process ends (intuiTUIve's handlers, installed only while a session is
live, chained to your own). A program that exits some other way, after
`read_page` or after the app, calls `noctiluca::stop_all(timeout)` first.
The binary does so on every way out, and on a panic.

## What is promised

For 1.x: the items above, with the crate docs' sections on what is
promised, the environment, limits and lifecycle. Enums and output records
are `#[non_exhaustive]`; option structs have setters. `Engine` is sealed:
a program cannot write its own backend (opening it later would be a
minor). What pages look like is not promised.

## Testing with no browser

The crate's tests run on saved snapshots of pages, through an engine of
their own. The test-only `__fake-engine` Cargo feature (outside SemVer)
builds a `noctiluca` that replays the snapshots in the folder
`NOCTILUCA_FAKE_ENGINE` names instead of starting Chrome; the end-to-end
test and the docs recordings run the binary so. A build without the
feature ignores the variable. Never enable it in a build for users.

The crate's `capture` example saves Chrome's snapshots of local pages:

```sh
cargo run -p noctiluca --example capture -- OUT_DIR page.html …
```
