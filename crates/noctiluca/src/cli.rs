//! The `noctiluca` binary: its command line, the way out and the engine it
//! starts. `src/main.rs` only calls [`main`]. See `noctiluca --help` and
//! [`docs/design/browser.md`](https://buchochelliq-labs.github.io/rs-rich-cli/design/browser/).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use crate::actions::{self, ACTIONS};
use crate::args::{Args, Run, USAGE, parse_args};
use crate::bookmarks::{self, Bookmarks};
use crate::cdp::{ChromeBackend, ChromeOptions};
use crate::config::{Config, View, data_dir};
use crate::engine::Engine;
use crate::url::file_url;

/// How long the way out waits for the tabs to stop their browsers.
const STOP: Duration = Duration::from_secs(5);

/// The control socket this session listens on, closed on every way out.
static CONTROL: std::sync::Mutex<Option<crate::control::ControlLink>> = std::sync::Mutex::new(None);

/// The binary's `main`.
pub fn main() -> ExitCode {
    // Every way out stops the tabs, so each browser stops and its
    // temporary profile is removed: the end of `main` below, a panic, and
    // SIGTERM, SIGHUP, SIGQUIT or SIGINT (which end the process without
    // unwinding), in the app and outside it (`ending`). Ctrl+C is a key in
    // the app, and quits it.
    let panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        panic(info);
        stop_browsers();
    }));
    rich_intuituive::interact::on_terminate(|| {
        #[cfg(unix)]
        crate::ending::begin();
        stop_browsers();
    });
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = run(&args);
    #[cfg(unix)]
    crate::ending::wait();
    stop_browsers();
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("noctiluca: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Stop each tab, which drops its engine (its browser stops, its temporary
/// profile goes), then end any browser still running: the raster view's,
/// or a tab's that did not stop in time.
fn stop_browsers() {
    if let Some(link) = CONTROL.lock().unwrap_or_else(|e| e.into_inner()).take() {
        link.close();
    }
    crate::tab::stop_all(STOP);
    rich_embed::end_all();
}

fn run(args: &[String]) -> std::io::Result<ExitCode> {
    let result = match parse_args(args) {
        Ok(Run::Help) => {
            println!("{USAGE}");
            Ok(())
        }
        Ok(Run::Version) => {
            println!("noctiluca {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Ok(Run::Keys { site, config }) => keys(site.as_deref(), config.as_deref()),
        Ok(Run::ControlHelp) => {
            println!("{}", crate::control::ACTION_USAGE);
            Ok(())
        }
        Ok(Run::Ls { json }) => ls(json),
        Ok(Run::Action(action)) => return Ok(control_action(&action)),
        Ok(Run::Browse(parsed)) if parsed.split.is_some() => split(&parsed, args),
        Ok(Run::Browse(args)) => browse(args),
        Err(error) => {
            eprintln!("noctiluca: {error}\n\n{USAGE}");
            return Ok(ExitCode::from(2));
        }
    };
    result.map(|()| ExitCode::SUCCESS)
}

/// `noctiluca ls`.
fn ls(json: bool) -> std::io::Result<()> {
    println!("{}", crate::control::ls(json)?);
    Ok(())
}

/// `noctiluca action …`: its reply on stdout; a refusal on stderr, and
/// exit status 1.
fn control_action(action: &crate::control::ActionArgs) -> ExitCode {
    match crate::control::action(action) {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("noctiluca: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `--control`, `--read-only` or `[agent] control`: listen on the control
/// socket, kept for the way out to close.
fn listen(args: &Args, config: &Config) -> std::io::Result<Option<crate::control::ControlLink>> {
    if !(args.control || args.read_only || config.agent.control) {
        return Ok(None);
    }
    let read_only = args.read_only || config.agent.read_only;
    // With a kept profile an agent acts signed in, and what pages say
    // reaches it: say so (`--read-only` lets it read only).
    if !read_only && (args.profile.is_some() || config.profile.is_some()) {
        eprintln!(
            "noctiluca: note: --control with a kept profile lets scripts act on your signed-in \
             sites; --read-only lets them read only"
        );
    }
    let link = crate::control::ControlLink::bind(read_only)
        .map_err(|e| std::io::Error::new(e.kind(), format!("--control: {e}")))?;
    *CONTROL.lock().unwrap_or_else(|e| e.into_inner()) = Some(link.clone());
    Ok(Some(link))
}

/// `--split DIR`: the same command line, less `--split`, in a new pane of
/// the terminal beside this one; this process returns at once.
fn split(args: &Args, line: &[String]) -> std::io::Result<()> {
    use crate::host::{Split, detect};
    let direction = args.split.expect("--split");
    let host = detect().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "--split needs a terminal that can split: tmux, WezTerm, kitty (with remote \
             control on), zellij, or one with terminal-browser's socket",
        )
    })?;
    let mut command = vec![std::env::current_exe()?.display().to_string()];
    command.extend(crate::args::without_split(line));
    let pane = host
        .split(&Split::new(direction, command))
        .map_err(|e| std::io::Error::other(format!("--split: {e} ({})", host.name())))?;
    if pane.id.is_empty() {
        eprintln!("noctiluca: opened {} in {}", direction.name(), host.name());
    } else {
        eprintln!(
            "noctiluca: opened {} in {} (pane {})",
            direction.name(),
            host.name(),
            pane.id
        );
    }
    Ok(())
}

/// `noctiluca keys`: every action's keys, and a site's own.
fn keys(site: Option<&str>, path: Option<&Path>) -> std::io::Result<()> {
    let config = Config::load(path)?;
    for warning in &config.warnings {
        eprintln!("noctiluca: config: {warning}");
    }
    let (keymap, warnings) = actions::keymap(config.preset, &config.keys);
    for warning in warnings {
        eprintln!("noctiluca: config: {warning}");
    }
    match site {
        None => {
            for action in ACTIONS {
                println!(
                    "{:>16}  {:<16}  {}",
                    actions::keys_label(&keymap, action.id),
                    action.id,
                    action.label
                );
            }
            for site in &config.sites {
                for key in &site.keys {
                    println!(
                        "{:>16}  {}  [site {}]",
                        key.keys,
                        key.target.describe(),
                        site.pattern
                    );
                }
            }
        }
        Some(host) => {
            let url = if host.contains("://") {
                host.to_string()
            } else {
                format!("https://{host}/")
            };
            let matching: Vec<_> = config
                .sites
                .iter()
                .filter(|s| crate::config::site_match(&s.pattern, &url).is_some())
                .collect();
            if matching.is_empty() {
                println!("No site keys for {host}.");
            }
            for site in matching {
                for key in &site.keys {
                    println!(
                        "{:>16}  {}  [site {}]",
                        key.keys,
                        key.target.describe(),
                        site.pattern
                    );
                }
            }
        }
    }
    Ok(())
}

/// What the words on the command line open.
fn start_url(args: &Args, config: &Config, marks: &Bookmarks) -> Option<String> {
    if args.target.is_empty() {
        return None;
    }
    if let [one] = args.target.as_slice() {
        let path = Path::new(one);
        if path.exists() && !one.contains("://") {
            return file_url(path).ok();
        }
    }
    let typed = args.target.join(" ");
    Some(
        config
            .destination(&typed, "about:blank", &marks.items)
            .url()
            .to_string(),
    )
}

/// The engine: Chrome; or, built with the test-only `__fake-engine`
/// feature, a test's saved snapshots when `NOCTILUCA_FAKE_ENGINE` names
/// their directory (the end-to-end test and the docs tape run the binary
/// so, with no browser). A release build ignores the variable.
fn engine(args: &Args, config: &Config, switches: &[String]) -> std::io::Result<Box<dyn Engine>> {
    #[cfg(feature = "__fake-engine")]
    if let Some(dir) = std::env::var_os("NOCTILUCA_FAKE_ENGINE") {
        // Videos play from Chrome's recorded frames, when there are some.
        let frames = Path::new(&dir).join("frames");
        let engine = crate::testing::FakeEngine::from_dir(Path::new(&dir))?;
        return Ok(Box::new(if frames.is_dir() {
            engine.replaying(&frames)
        } else {
            engine
        }));
    }
    let profile = kept_profile(args, config)?;
    let binary = named_chrome(args);
    let (columns, rows) = terminal_size();
    // Sound: resolved in `browse` (crate::args::sound_on).
    let mut options = ChromeOptions::new(columns, rows)
        .audio(config.audio)
        .no_js(args.no_js)
        .transparent(args.transparent || config.transparent)
        .switches(switches.to_vec());
    if let Some(binary) = binary {
        options = options.binary(binary);
    }
    if let Some(profile) = profile {
        options = options.profile(profile);
    }
    let backend = ChromeBackend::start(options)?;
    Ok(Box::new(backend))
}

/// The browser the user named: `--chrome`, else `RICH_EMBED_CHROME`.
fn named_chrome(args: &Args) -> Option<PathBuf> {
    args.chrome
        .clone()
        .or_else(|| std::env::var_os("RICH_EMBED_CHROME").map(PathBuf::from))
}

/// The kept profile's directory, when one is asked for. It lives in the
/// data directory, never in a shared one: with no data directory (no HOME,
/// no XDG_DATA_HOME), it is refused.
fn kept_profile(args: &Args, config: &Config) -> std::io::Result<Option<PathBuf>> {
    args.profile
        .as_ref()
        .or(config.profile.as_ref())
        .map(|name| profile_dir(data_dir(), name))
        .transpose()
}

/// Where the kept profile `name` lives: `profiles/NAME` in the data
/// directory. Refused when there is none, rather than placed in a
/// directory other users share.
fn profile_dir(data: Option<PathBuf>, name: &str) -> std::io::Result<PathBuf> {
    let data = data.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!(
                "--profile {name}: no data directory to keep it in (set HOME or an absolute \
                 XDG_DATA_HOME)"
            ),
        )
    })?;
    Ok(data.join("profiles").join(name))
}

/// `--ssh HOST`'s tunnel, waited for (ssh may prompt meanwhile).
fn open_tunnel(host: &str, args: &Args) -> std::io::Result<crate::ssh::TunnelLink> {
    let mut options = crate::ssh::SshOptions::new(host);
    options.args = args.ssh_args.clone();
    if args.profile.is_some() {
        eprintln!(
            "noctiluca: note: with --ssh, the kept profile's cookies for localhost are \
             shared with the far side's localhost"
        );
    }
    eprintln!("noctiluca: connecting to {host} over SSH (Ctrl+C stops)…");
    let tunnel = crate::ssh::Tunnel::open(options, Duration::from_secs(120))
        .map_err(|e| std::io::Error::new(e.kind(), format!("--ssh: {e}")))?;
    Ok(crate::ssh::TunnelLink::new(tunnel))
}

fn terminal_size() -> (u16, u16) {
    let var = |name: &str| std::env::var(name).ok().and_then(|v| v.parse().ok());
    (var("COLUMNS").unwrap_or(100), var("LINES").unwrap_or(40))
}

fn browse(args: Args) -> std::io::Result<()> {
    #[cfg(unix)]
    crate::ending::watch(|| {
        // The browsers first: a tab waiting for its page's answer has none
        // to wait for then, and stops at once.
        rich_embed::end_all();
        stop_browsers();
    });
    let mut config = Config::load(args.config.as_deref())?;
    if args.dump.is_none()
        && args.view.unwrap_or(config.view) == View::Raster
        && let Some(why) = raster_refuses(&args)
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, why));
    }
    if let Some(data) = data_dir() {
        crate::own_files::tighten(&data);
    }
    if let Some(fps) = args.fps {
        config.fps = fps;
    }
    config.audio = crate::args::sound_on(&args, config.audio, crate::pictures::over_ssh());
    config.transparent |= args.transparent;
    config.adapt = crate::args::adapt_of(&args, config.adapt)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    // The history and the session's tabs, unless the config turns them
    // off: then nothing is read and nothing is written.
    let history = match crate::history::default_path() {
        Some(path) if config.history() => crate::history::History::load(&path),
        _ => crate::history::History::default(),
    };
    let tabs = match crate::history::session_path() {
        Some(path) if config.restore() => crate::history::Tabs::load(&path),
        Some(path) if config.history() => crate::history::Tabs::fresh(&path),
        _ => crate::history::Tabs::default(),
    };
    let marks = bookmarks::default_path()
        .map(|p| Bookmarks::load(&p))
        .transpose()
        .map_err(std::io::Error::from)?
        .unwrap_or_default();
    let url = start_url(&args, &config, &marks);
    // `--ssh`: the tunnel first, while the terminal is still the shell's,
    // so ssh can ask for a password or a host key. It lives until the
    // browser ends; dropping it stops ssh.
    let tunnel = args
        .ssh
        .as_ref()
        .map(|host| open_tunnel(host, &args))
        .transpose()?;
    let switches = tunnel
        .as_ref()
        .map(|t| {
            t.0.lock()
                .unwrap_or_else(|e| e.into_inner())
                .chrome_switches()
        })
        .unwrap_or_default();
    if let Some(how) = args.dump {
        for warning in &config.warnings {
            eprintln!("noctiluca: config: {warning}");
        }
        let url = url.unwrap_or_default();
        let page = crate::dump::read_page(
            engine(&args, &config, &switches)?,
            &url,
            Duration::from_secs(60),
        )?;
        println!("{}", crate::dump::dump(&page, how));
        return Ok(());
    }
    if args.view.unwrap_or(config.view) == View::Raster {
        return raster(
            &args,
            &config,
            url.unwrap_or_else(|| "about:blank".into()),
            switches,
        );
    }
    let engine = engine(&args, &config, &switches)?;
    let control = listen(&args, &config)?;
    // The look: the flag's theme, else the file's; with neither, the
    // light theme on a terminal that says its background is light, and
    // otherwise intuiTUIve's default. Then the user's stylesheet.
    let theme = match args.theme.as_deref().or(config.theme()) {
        Some(name) => rich_intuituive::Theme::chosen(name),
        None if rich_intuituive::Theme::terminal_is_dark() == Some(false) => {
            Some(rich_intuituive::Theme::tide_light())
        }
        None => None,
    };
    let sheet = match &args.stylesheet {
        Some(given) => Some(crate::config::sheet_path(given, None)),
        None => config.stylesheet(),
    };
    let mut options = crate::app::Options::default()
        .config(config)
        .bookmarks(marks)
        .history(history)
        .tabs(tabs)
        .tunnel(tunnel)
        .control(control);
    if let Some(url) = url {
        options = options.url(url);
    }
    if let Some(view) = args.view {
        options = options.view(view);
    }
    if let Some(images) = args.images {
        options = options.images(images);
    }
    let mut app = crate::app::app(engine, options);
    if let Some(theme) = theme {
        app = app.theme(theme);
    }
    if let Some(sheet) = sheet {
        app = app.stylesheet_file(sheet);
    }
    app
        // `--no-mouse`: never captured; else captured full-screen, intuiTUIve's
        // rule (a drag over text still selects and copies it).
        .mouse(args.no_mouse.then_some(false))
        .run()
}

/// Why the raster view does not start: a switch that it would pass over in
/// silence, with the page's script on or no socket to be found.
fn raster_refuses(args: &Args) -> Option<String> {
    [
        ("--no-js", args.no_js),
        ("--control", args.control),
        ("--read-only", args.read_only),
    ]
    .into_iter()
    .find(|(_, given)| *given)
    .map(|(switch, _)| {
        format!("{switch} does nothing in the raster view: leave it out, or choose another view")
    })
}

/// The raster view, for debugging: the page as Chrome paints it, in half
/// blocks, through rs-rich-embed's web view.
fn raster(args: &Args, config: &Config, url: String, switches: Vec<String>) -> std::io::Result<()> {
    use rich_intuituive::prelude::*;
    let (audio, profile) = (config.audio, kept_profile(args, config)?);
    if config.agent.control {
        eprintln!("noctiluca: note: the raster view has no control socket");
    }
    let binary = named_chrome(args).or_else(crate::cdp::find_chrome);
    App::new(move || {
        let mut engine = rich_embed::ChromeEngine::new()
            .allow_debugging_port(true)
            .audio(audio)
            .args(switches.clone());
        if let Some(binary) = binary {
            engine = engine.binary(binary);
        }
        if let Some(profile) = profile.clone() {
            engine = engine.profile(profile);
        }
        rich_embed::web_view_with(engine, url)
            .address_bar(true)
            .node()
            .on_key("ctrl+q", |cx| cx.quit())
    })
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_profile_needs_a_data_directory() {
        let error = profile_dir(None, "work").unwrap_err();
        assert!(error.to_string().contains("no data directory"), "{error}");
        assert_eq!(
            profile_dir(Some(PathBuf::from("/data/noctiluca")), "work").unwrap(),
            PathBuf::from("/data/noctiluca/profiles/work")
        );
    }
}
