//! Noctiluca's configuration: `noctiluca/config.toml` in the platform
//! config directory, or the file `--config` names. A documented sample is
//! `config.sample.toml` beside this crate's manifest.
//!
//! - `[shortcuts]`: keywords (`gh = "https://github.com/search?q={}"`),
//!   over the built-ins, which a `false` removes.
//! - `[search]`: the search engine (`url`, with `{}` for the query).
//! - `[keys]`: `preset` (`vim` or `plain`) and `action = "keys"` lines.
//! - `[startup]`: `home` and `view` (`projection`, `reader`, `raster`).
//! - `[media]`: `audio`, `fps` (moving pictures' ceiling), `images`,
//!   `bandwidth` (bytes a second for moving pictures: `"512K"`, `"4M"`).
//! - `[profile]`: `name`, a kept profile (opt-in).
//! - `[look]`: `theme` (`auto`, `tide-dark`, `tide-light`, a palette
//!   theme's name) and `stylesheet`, a file over it.
//! - `[adapt]`: each terminal adaptation by name (`collapse-nav = false`),
//!   on or off; see the crate's `adapt` module.
//! - `[site."PATTERN"]`: per-site `view`, `images`, `audio`, `fps`,
//!   `width`, `keyword` and `[site."PATTERN".keys]`.
//!
//! An unknown key is a warning, never an error, so an old config opens.
//! Edits ([`save_site_key`], [`remove_site_key`]) go through `toml_edit`,
//! so the user's comments and layout survive, and are written atomically.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::adapt::{Adapt, RULES, Rule};
use crate::url::{complete_address, encode_query, host, looks_like_address};

/// What a theme's name may be, for a warning.
pub(crate) const THEME_NAMES: &str = "a theme's name: auto, tide-dark, tide-light, dark, light, \
     mono, or a palette theme (textual-dark, nord, gruvbox, dracula, tokyo-night, …)";

/// A stylesheet's path as the user wrote it: `~/` is the home directory,
/// and a relative path starts at `base`.
pub(crate) fn sheet_path(written: &Path, base: Option<&Path>) -> PathBuf {
    if let Ok(rest) = written.strip_prefix("~")
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    match base {
        Some(base) => base.join(written),
        None => written.to_path_buf(),
    }
}

/// A view of a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum View {
    /// Chrome's geometry snapped to cells (decision 9's default).
    #[default]
    Projection,
    /// The blocks reflowed into one column.
    Reader,
    /// Chrome's own pixels, in half blocks: a debug view.
    Raster,
    /// Chrome's own pixels with the page model under them (#818): in
    /// Kitty graphics, where it is the first view, in Sixel or iTerm2's
    /// images, or in block characters with the page's text as text.
    Pixels,
}

impl View {
    /// `projection`, `reader`, `raster` or `pixels`.
    pub fn parse(text: &str) -> Option<View> {
        match text {
            "projection" => Some(View::Projection),
            "reader" => Some(View::Reader),
            "raster" => Some(View::Raster),
            "pixels" => Some(View::Pixels),
            _ => None,
        }
    }

    /// Its name in the config and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            View::Projection => "projection",
            View::Reader => "reader",
            View::Raster => "raster",
            View::Pixels => "pixels",
        }
    }
}

/// How images reach the terminal: the config's word (`[media] images`,
/// `--images`), whichever graphics protocol it then uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Images {
    /// What the terminal is likely to speak.
    #[default]
    Auto,
    /// Block characters (`blocks`, or `ansi`): any terminal with colour.
    Ansi,
    /// The Kitty graphics protocol.
    Kitty,
    /// Sixel.
    Sixel,
    /// iTerm2's inline images.
    Iterm2,
    /// No pictures: alt text only.
    None,
}

impl Images {
    /// `auto`, `blocks` (or `ansi`), `kitty`, `sixel`, `iterm2` or `none`.
    pub fn parse(text: &str) -> Option<Images> {
        Some(match text {
            "auto" => Images::Auto,
            "ansi" | "blocks" => Images::Ansi,
            "kitty" => Images::Kitty,
            "sixel" => Images::Sixel,
            "iterm2" => Images::Iterm2,
            "none" => Images::None,
            _ => return None,
        })
    }
}

/// Which default key set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Preset {
    /// `o`, `f`, `/`, `H` and `L`, `g t`: the vim-like browsers' keys.
    #[default]
    Vim,
    /// Arrows, `Alt+Left` and `Alt+Right`, `Ctrl+F`, `Ctrl+T`.
    Plain,
}

/// A keyword: a template with `{}` for the query, and a home address for
/// the keyword alone.
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct Shortcut {
    pub template: Option<String>,
    pub home: String,
}

/// What a site key does (`[site."…".keys]`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Target {
    /// A built-in action from the registry, by id.
    Action(String),
    /// Activate the `nth` (from 1) element with this role and accessible
    /// name, looked up in the AX tree when the key is pressed.
    Element {
        /// Its role's name.
        role: String,
        /// Its accessible name.
        name: String,
        /// Which of those, from 1.
        nth: usize,
    },
    /// Several, in order.
    Sequence(Vec<Target>),
}

impl Target {
    /// How the overlay and `noctiluca keys` say it.
    pub fn describe(&self) -> String {
        match self {
            Target::Action(id) => id.clone(),
            Target::Element { role, name, nth } if *nth > 1 => {
                format!("{role} {name:?} (match {nth})")
            }
            Target::Element { role, name, .. } => format!("{role} {name:?}"),
            Target::Sequence(all) => all
                .iter()
                .map(Target::describe)
                .collect::<Vec<_>>()
                .join(", then "),
        }
    }
}

/// A key bound on a site.
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct SiteKey {
    pub keys: String,
    pub target: Target,
}

/// A `[site."…"]` table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct Site {
    pub pattern: String,
    pub keys: Vec<SiteKey>,
    pub view: Option<View>,
    pub images: Option<bool>,
    pub audio: Option<bool>,
    pub fps: Option<u32>,
    pub width: Option<u16>,
    pub keyword: Option<String>,
}

/// How specifically `pattern` matches `url`, if it does: a URL prefix
/// over an exact host over a wildcard, a longer one over a shorter.
#[doc(hidden)]
pub fn site_match(pattern: &str, url: &str) -> Option<(u8, usize)> {
    let pattern = pattern.trim();
    if pattern.contains("://") {
        return url.starts_with(pattern).then_some((3, pattern.len()));
    }
    let host = host(url)?;
    let pattern = pattern.to_ascii_lowercase();
    if let Some(domain) = pattern.strip_prefix("*.") {
        let under = host == domain || host.ends_with(&format!(".{domain}"));
        return under.then_some((1, domain.len()));
    }
    (host == pattern).then_some((2, pattern.len()))
}

/// Noctiluca's settings: `config.toml`, read ([`Config::load`],
/// [`Config::parse`]).
///
/// The file's format is a promise (the config guide): an unknown key, table
/// or value is a warning ([`Config::warnings`]), never an error, so an old
/// config opens in a newer Noctiluca and a newer one in an older.
///
/// ```
/// use noctiluca::config::{Config, View};
///
/// let config = Config::parse("[startup]\nview = \"reader\"\n[media]\nfps = 12\nsparkle = 1\n")?;
/// assert_eq!(config.view(), View::Reader);
/// assert_eq!(config.fps(), 12);
/// assert_eq!(config.warnings().len(), 1);
/// # Ok::<(), noctiluca::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub(crate) shortcuts: BTreeMap<String, Shortcut>,
    /// The search engine, `{}` for the query.
    pub(crate) search: String,
    pub(crate) preset: Preset,
    /// `action = "keys"` overrides, as written.
    pub(crate) keys: Vec<(String, String)>,
    pub(crate) home: Option<String>,
    pub(crate) view: View,
    /// Whether `[startup] view` was written: else the first view is the
    /// terminal's best ([`crate::pixel_view::is_default`]).
    pub(crate) view_set: bool,
    pub(crate) audio: bool,
    /// The most frames a second a moving picture shows.
    pub(crate) fps: u32,
    pub(crate) images: Images,
    /// `[media] blocks`: the block characters pictures and the pixel view
    /// are drawn with where the terminal has no graphics.
    pub(crate) blocks: rich_art::cells::CellGlyphs,
    /// Bytes a second moving pictures may send the terminal; `None`:
    /// rs-rich-art's guess (4 MB on this machine, 256 kB over SSH).
    pub(crate) bandwidth: Option<u64>,
    /// A kept profile's name, if one is asked for.
    pub(crate) profile: Option<String>,
    pub(crate) sites: Vec<Site>,
    /// The terminal adaptations that are on.
    pub(crate) adapt: Adapt,
    /// `[startup] transparent`: where a page sets no background of its
    /// own, the terminal's own background shows (see `--transparent`).
    pub(crate) transparent: bool,
    /// `[look] theme`: the chrome's theme, a name `Theme::chosen` knows.
    pub(crate) theme: Option<String>,
    /// `[look] stylesheet`: a stylesheet over the theme, as written.
    pub(crate) stylesheet: Option<PathBuf>,
    /// `[startup] history`: the pages visited are kept (on).
    pub(crate) history: bool,
    /// `[startup] restore`: the tabs of the last session come back when
    /// no address is given (on).
    pub(crate) restore: bool,
    /// `[agent]`: the control socket and "send to agent".
    pub(crate) agent: Agent,
    /// What was not understood, for the user.
    pub(crate) warnings: Vec<String>,
    /// The file it came from, which edits go to.
    pub(crate) path: Option<PathBuf>,
}

/// Where "send to agent" (`agent.send`, Ctrl+G) sends what was picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendTo {
    /// The clipboard (OSC 52 where the terminal takes it).
    #[default]
    Clipboard,
    /// The pane beside this one, through the terminal's API: an agent's
    /// pane in a split.
    Neighbor,
    /// The terminal's pane with this id (tmux's `%3`, WezTerm's `12`).
    Pane(String),
}

impl SendTo {
    /// `clipboard`, `pane` (the neighbour) or `pane:ID`.
    pub fn parse(text: &str) -> Option<SendTo> {
        match text {
            "clipboard" => Some(SendTo::Clipboard),
            "pane" => Some(SendTo::Neighbor),
            _ => text
                .strip_prefix("pane:")
                .filter(|id| !id.is_empty())
                .map(|id| SendTo::Pane(id.to_string())),
        }
    }
}

/// `[agent]`: the control socket and "send to agent" (#816).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct Agent {
    /// `control`: listen on the control socket (`--control`).
    pub control: bool,
    /// `read_only`: the socket refuses every verb that changes anything
    /// (`--read-only`).
    pub read_only: bool,
    /// `send`: where Ctrl+G sends.
    pub send: SendTo,
    /// `schemes`: the address schemes the control socket's `open` takes
    /// beyond `http`, `https` and `about` (`file`, `chrome`, …).
    pub schemes: Vec<String>,
}

/// A URL scheme's name: a letter, then letters, digits, `+`, `-` or `.`.
fn valid_scheme(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && name.len() <= 32
}

/// A byte count: a number, or a string with `K` or `M` (1024s) after it.
/// At least 1 kB a second.
fn parse_bytes(value: &toml::Value) -> Option<u64> {
    let bytes = match value {
        toml::Value::Integer(n) => u64::try_from(*n).ok()?,
        toml::Value::String(s) => {
            let s = s.trim();
            let (number, unit) = match s.char_indices().last()? {
                (at, 'k' | 'K') => (&s[..at], 1024),
                (at, 'm' | 'M') => (&s[..at], 1024 * 1024),
                _ => (s, 1),
            };
            number.trim().parse::<u64>().ok()?.checked_mul(unit)?
        }
        _ => return None,
    };
    (bytes >= 1024).then_some(bytes)
}

/// The search engine when none is set: DuckDuckGo's HTML search, with no
/// tracking parameters.
#[doc(hidden)]
pub const DEFAULT_SEARCH: &str = "https://html.duckduckgo.com/html/?q={}";

/// The built-in keywords.
#[doc(hidden)]
pub fn builtin_shortcuts() -> BTreeMap<String, Shortcut> {
    let make = |template: &str, home: &str| Shortcut {
        template: Some(template.to_string()),
        home: home.to_string(),
    };
    BTreeMap::from([
        (
            "rs".to_string(),
            make(
                "https://docs.rs/releases/search?query={}",
                "https://docs.rs",
            ),
        ),
        (
            "crates".to_string(),
            make("https://crates.io/search?q={}", "https://crates.io"),
        ),
        (
            "mdn".to_string(),
            make(
                "https://developer.mozilla.org/en-US/search?q={}",
                "https://developer.mozilla.org",
            ),
        ),
        (
            "gh".to_string(),
            make("https://github.com/search?q={}", "https://github.com"),
        ),
    ])
}

impl Default for Config {
    fn default() -> Self {
        Config {
            shortcuts: builtin_shortcuts(),
            search: DEFAULT_SEARCH.to_string(),
            preset: Preset::Vim,
            keys: Vec::new(),
            home: None,
            view: View::Projection,
            view_set: false,
            audio: false,
            fps: 30,
            images: Images::Auto,
            blocks: rich_art::cells::CellGlyphs::Quadrants,
            bandwidth: None,
            profile: None,
            sites: Vec::new(),
            adapt: Adapt::default(),
            transparent: false,
            theme: None,
            stylesheet: None,
            history: true,
            restore: true,
            agent: Agent::default(),
            warnings: Vec::new(),
            path: None,
        }
    }
}

/// Where a platform keeps an app's configuration.
#[doc(hidden)]
pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("HOME").map(|h| h.join(".config"))
    };
    chosen("XDG_CONFIG_HOME", base.map(|b| b.join("noctiluca")))
}

/// Where Noctiluca keeps its data: kept profiles and bookmarks.
#[doc(hidden)]
pub fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("HOME").map(|h| h.join(".local/share"))
    };
    chosen("XDG_DATA_HOME", base.map(|b| b.join("noctiluca")))
}

/// A variable's value, when set and not empty.
fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The directory `xdg` (`XDG_CONFIG_HOME` or `XDG_DATA_HOME`) chooses,
/// over the platform's: [`dir_of`] for this process, its move said once.
fn chosen(xdg: &'static str, platform: Option<PathBuf>) -> Option<PathBuf> {
    static SAID: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let found = dir_of(platform, var(xdg))?;
    if let Some(new) = &found.moved_to {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if !said.contains(&xdg) {
            said.push(xdg);
            eprintln!(
                "noctiluca: note: {xdg} is set, so Noctiluca's files are now kept in {}; {} \
                 still holds them and was used this once: move its files there",
                crate::clean::clean(&new.display().to_string()),
                crate::clean::clean(&found.dir.display().to_string()),
            );
        }
    }
    Some(found.dir)
}

/// Where a directory of Noctiluca's is, and where it moved to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Dir {
    /// The directory to use this run.
    pub dir: PathBuf,
    /// Set when an XDG variable moved it, the old one holds files and the
    /// new one does not exist yet: the new place. `dir` is the old one,
    /// used this once.
    pub moved_to: Option<PathBuf>,
}

/// rs-rich-cli's rule (#955 item 6) on every system: an absolute
/// `$XDG_…_HOME/noctiluca` wins (a relative one is ignored, as the XDG
/// specification says), else the platform's place. On Linux the two are
/// the same unless the variable is set elsewhere. When the variable moves
/// the directory and the old one holds files while the new one does not
/// exist, the old one is used this once, and the move is said.
pub(crate) fn dir_of(platform: Option<PathBuf>, xdg: Option<PathBuf>) -> Option<Dir> {
    let Some(new) = xdg
        .filter(|path| path.is_absolute())
        .map(|path| path.join("noctiluca"))
    else {
        return platform.map(|dir| Dir {
            dir,
            moved_to: None,
        });
    };
    if let Some(old) = platform
        && old != new
        && std::fs::symlink_metadata(&new).is_err()
        && std::fs::read_dir(&old).is_ok_and(|mut entries| entries.next().is_some())
    {
        return Some(Dir {
            dir: old,
            moved_to: Some(new),
        });
    }
    Some(Dir {
        dir: new,
        moved_to: None,
    })
}

/// The config file's usual place.
#[doc(hidden)]
pub fn default_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.toml"))
}

fn template_home(template: &str) -> String {
    match template.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            format!("{scheme}://{host}")
        }
        None => template.to_string(),
    }
}

/// The most a `config.toml` may hold.
pub(crate) const MAX_CONFIG: u64 = 1 << 20;

impl Config {
    /// Read `path`, or the usual place (`noctiluca/config.toml` in the
    /// config directory); a missing file in the usual place is the
    /// defaults.
    ///
    /// # Errors
    ///
    /// [`Error::Config`] for a file that is not TOML or is over 1 MiB;
    /// [`Error::Io`] when it cannot be read, or `path` names no file.
    pub fn load(path: Option<&Path>) -> Result<Config, Error> {
        let explicit = path.is_some();
        let Some(path) = path.map(Path::to_path_buf).or_else(default_path) else {
            return Ok(Config::default());
        };
        match crate::bookmarks::read_capped(&path, MAX_CONFIG) {
            Ok(Some(text)) => {
                let mut config = Config::parse_from(&text, Some(&path))?;
                config.path = Some(path);
                Ok(config)
            }
            Ok(None) => Err(Error::config(
                Some(path),
                format!("larger than {} MiB", MAX_CONFIG >> 20),
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !explicit => Ok(Config {
                path: Some(path),
                ..Config::default()
            }),
            Err(e) => Err(Error::Io(io::Error::new(
                e.kind(),
                format!("{}: {e}", path.display()),
            ))),
        }
    }

    /// The config in `text`. A TOML syntax error is an error; anything
    /// not understood is a warning ([`Config::warnings`]).
    ///
    /// # Errors
    ///
    /// [`Error::Config`], with its line, for text that is not TOML.
    pub fn parse(text: &str) -> Result<Config, Error> {
        Config::parse_from(text, None)
    }

    /// What was not understood, for the user: unknown keys, tables and
    /// values, each kept at its default.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The file it was read from, which edits go to.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// `[look] theme`: the chrome's theme by name, if one is set.
    pub fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }

    /// `[look] stylesheet`: the stylesheet over the theme, if one is set:
    /// `~/` is the home directory, and a relative path starts at the
    /// config file's directory.
    pub fn stylesheet(&self) -> Option<PathBuf> {
        let written = self.stylesheet.as_deref()?;
        Some(sheet_path(
            written,
            self.path.as_deref().and_then(Path::parent),
        ))
    }

    /// `[search] url`: the search engine, `{}` for the query.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// `[keys] preset`: the default key set.
    pub fn preset(&self) -> Preset {
        self.preset
    }

    /// `[startup] home`: the first page, when no address is given.
    pub fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }

    /// `[startup] view`: the first view.
    pub fn view(&self) -> View {
        self.view
    }

    /// `[startup] transparent`: the terminal's background shows where a
    /// page sets none of its own.
    pub fn transparent(&self) -> bool {
        self.transparent
    }

    /// `[startup] history`: whether the pages visited are kept.
    pub fn history(&self) -> bool {
        self.history
    }

    /// `[startup] restore`: whether the last session's tabs come back
    /// when no address is given. Off with the history off.
    pub fn restore(&self) -> bool {
        self.restore && self.history
    }

    /// `[media] audio`: whether pages may play sound.
    pub fn audio(&self) -> bool {
        self.audio
    }

    /// `[media] fps`: the most frames a second a moving picture shows.
    pub fn fps(&self) -> u32 {
        self.fps
    }

    /// `[media] images`: how pictures reach the terminal.
    pub fn images(&self) -> Images {
        self.images
    }

    /// `[media] blocks`: the block characters the pixel view is drawn with
    /// where the terminal has no graphics (`half`, `quadrants`, the
    /// default, or `sextants`, for a terminal or font that has Unicode
    /// 13's).
    pub fn blocks(&self) -> rich_art::cells::CellGlyphs {
        self.blocks
    }

    /// `[media] bandwidth`: bytes a second moving pictures may send the
    /// terminal; `None`, a guess.
    pub fn bandwidth(&self) -> Option<u64> {
        self.bandwidth
    }

    /// `[profile] name`: a kept profile, opt-in.
    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// `[agent] send`: where Ctrl+G sends what was picked.
    pub fn send_to(&self) -> &SendTo {
        &self.agent.send
    }

    #[doc(hidden)]
    pub fn adapt(&self) -> Adapt {
        self.adapt
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_adapt(mut self, adapt: Adapt) -> Config {
        self.adapt = adapt;
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_transparent(mut self, on: bool) -> Config {
        self.transparent = on;
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_bandwidth(mut self, bandwidth: Option<u64>) -> Config {
        self.bandwidth = bandwidth;
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_fps(mut self, fps: u32) -> Config {
        self.fps = fps;
        self
    }

    fn parse_from(text: &str, path: Option<&Path>) -> Result<Config, Error> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| Error::toml(path.map(Path::to_path_buf), text, &e))?;
        let mut config = Config::default();
        let mut warn = |w: String| config.warnings.push(w);
        let mut shortcuts = builtin_shortcuts();
        let mut search = None;
        let mut preset = Preset::Vim;
        let mut keys = Vec::new();
        let (mut home, mut view) = (None, View::Projection);
        let mut view_set = false;
        let mut transparent = false;
        let (mut theme, mut stylesheet) = (None, None);
        let (mut history, mut restore) = (true, true);
        let (mut audio, mut fps, mut images) = (false, 30u32, Images::Auto);
        let mut blocks = rich_art::cells::CellGlyphs::Quadrants;
        let mut bandwidth = None;
        let mut profile = None;
        let mut sites = Vec::new();
        let mut adapt = Adapt::default();
        let mut agent = Agent::default();
        for (section, value) in &table {
            let Some(body) = value.as_table() else {
                warn(format!("{section}: expected a table"));
                continue;
            };
            match section.as_str() {
                "shortcuts" => {
                    for (word, value) in body {
                        match value {
                            toml::Value::Boolean(false) => {
                                shortcuts.remove(word);
                            }
                            toml::Value::String(template) => {
                                let has_query = template.contains("{}");
                                shortcuts.insert(
                                    word.clone(),
                                    Shortcut {
                                        template: has_query.then(|| template.clone()),
                                        home: if has_query {
                                            template_home(template)
                                        } else {
                                            template.clone()
                                        },
                                    },
                                );
                            }
                            toml::Value::Table(t) => {
                                let template =
                                    t.get("search").and_then(|v| v.as_str()).map(str::to_string);
                                let home = t
                                    .get("home")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                                    .or_else(|| template.as_deref().map(template_home));
                                for key in t
                                    .keys()
                                    .filter(|k| !matches!(k.as_str(), "search" | "home"))
                                {
                                    warn(format!("shortcuts.{word}.{key}: unknown key"));
                                }
                                match home {
                                    Some(home) => {
                                        shortcuts.insert(word.clone(), Shortcut { template, home });
                                    }
                                    None => warn(format!("shortcuts.{word}: needs search or home")),
                                }
                            }
                            _ => warn(format!(
                                "shortcuts.{word}: expected an address, a table or false"
                            )),
                        }
                    }
                }
                "search" => {
                    for (key, value) in body {
                        match (key.as_str(), value.as_str()) {
                            ("url", Some(url)) if url.contains("{}") => {
                                search = Some(url.to_string())
                            }
                            ("url", _) => {
                                warn("search.url: expected an address with {} for the query".into())
                            }
                            _ => warn(format!("search.{key}: unknown key")),
                        }
                    }
                }
                "keys" => {
                    for (key, value) in body {
                        match (key.as_str(), value) {
                            ("preset", toml::Value::String(p)) => match p.as_str() {
                                "vim" => preset = Preset::Vim,
                                "plain" => preset = Preset::Plain,
                                other => {
                                    warn(format!("keys.preset: {other:?} is not vim or plain"))
                                }
                            },
                            (action, toml::Value::String(k)) => {
                                keys.push((action.to_string(), k.clone()))
                            }
                            (action, _) => {
                                warn(format!("keys.{action}: expected keys, as a string"))
                            }
                        }
                    }
                }
                "startup" => {
                    for (key, value) in body {
                        if key == "transparent" {
                            match value.as_bool() {
                                Some(on) => transparent = on,
                                None => warn("startup.transparent: expected true or false".into()),
                            }
                            continue;
                        }
                        if key == "history" || key == "restore" {
                            match value.as_bool() {
                                Some(on) if key == "history" => history = on,
                                Some(on) => restore = on,
                                None => warn(format!("startup.{key}: expected true or false")),
                            }
                            continue;
                        }
                        match (key.as_str(), value.as_str()) {
                            ("home", Some(h)) => home = Some(h.to_string()),
                            ("view", Some(v)) => match View::parse(v) {
                                Some(v) => {
                                    view = v;
                                    view_set = true;
                                }
                                None => warn(format!(
                                    "startup.view: {v:?} is not projection, reader, pixels or raster"
                                )),
                            },
                            _ => warn(format!("startup.{key}: unknown key")),
                        }
                    }
                }
                "media" => {
                    for (key, value) in body {
                        match (key.as_str(), value) {
                            ("audio", toml::Value::Boolean(b)) => audio = *b,
                            ("fps", toml::Value::Integer(n)) if (1..=60).contains(n) => {
                                fps = *n as u32
                            }
                            ("blocks", toml::Value::String(s)) => {
                                match rich_art::cells::CellGlyphs::parse(s) {
                                    Some(glyphs) => blocks = glyphs,
                                    None => warn(format!(
                                        "media.blocks: {s:?} is not half, quadrants or sextants"
                                    )),
                                }
                            }
                            ("images", toml::Value::String(s)) => match Images::parse(s) {
                                Some(i) => images = i,
                                None => warn(format!(
                                    "media.images: {s:?} is not auto, blocks, kitty, sixel, iterm2 or none"
                                )),
                            },
                            ("bandwidth", value) => match parse_bytes(value) {
                                Some(b) => bandwidth = Some(b),
                                None => warn(format!(
                                    "media.bandwidth: {value} is not a byte count (512K, 4M)"
                                )),
                            },
                            _ => warn(format!("media.{key}: unknown key or value")),
                        }
                    }
                }
                "profile" => {
                    for (key, value) in body {
                        match (key.as_str(), value.as_str()) {
                            ("name", Some(n)) if valid_profile(n) => profile = Some(n.to_string()),
                            ("name", _) => {
                                warn("profile.name: letters, digits, - and _ only".into())
                            }
                            _ => warn(format!("profile.{key}: unknown key")),
                        }
                    }
                }
                "adapt" => {
                    for (key, value) in body {
                        match (Rule::parse(key), value) {
                            (Some(rule), toml::Value::Boolean(on)) => adapt.set(rule, *on),
                            (Some(_), _) => warn(format!("adapt.{key}: expected true or false")),
                            (None, _) => warn(format!(
                                "adapt.{key}: not an adaptation (they are {})",
                                RULES.iter().map(|r| r.name).collect::<Vec<_>>().join(", ")
                            )),
                        }
                    }
                }
                "agent" => {
                    for (key, value) in body {
                        match (key.as_str(), value) {
                            ("control", toml::Value::Boolean(on)) => agent.control = *on,
                            ("read_only", toml::Value::Boolean(on)) => agent.read_only = *on,
                            ("send", toml::Value::String(s)) => match SendTo::parse(s) {
                                Some(to) => agent.send = to,
                                None => warn(format!(
                                    "agent.send: {s:?} is not clipboard, pane or pane:ID"
                                )),
                            },
                            ("schemes", toml::Value::Array(list)) => {
                                for item in list {
                                    match item.as_str().map(str::trim) {
                                        Some(scheme) if valid_scheme(scheme) => {
                                            agent.schemes.push(scheme.to_ascii_lowercase());
                                        }
                                        _ => warn(format!(
                                            "agent.schemes: {item} is not a scheme name"
                                        )),
                                    }
                                }
                            }
                            _ => warn(format!("agent.{key}: unknown key or value")),
                        }
                    }
                }
                "look" => {
                    for (key, value) in body {
                        match (key.as_str(), value.as_str()) {
                            ("theme", Some(name)) => {
                                if rich_intuituive::Theme::is_choice(name) {
                                    theme = Some(name.trim().to_string());
                                } else {
                                    warn(format!("look.theme: {name:?} is not {THEME_NAMES}"));
                                }
                            }
                            ("stylesheet", Some(path)) if !path.trim().is_empty() => {
                                stylesheet = Some(PathBuf::from(path));
                            }
                            ("theme", None) => warn(format!("look.theme: expected {THEME_NAMES}")),
                            ("stylesheet", _) => {
                                warn("look.stylesheet: expected a file's path".into())
                            }
                            _ => warn(format!("look.{key}: unknown key")),
                        }
                    }
                }
                "site" => {
                    for (pattern, value) in body {
                        match value.as_table() {
                            Some(t) => sites.push(parse_site(pattern, t, &mut warn)),
                            None => warn(format!("site.{pattern:?}: expected a table")),
                        }
                    }
                }
                other => warn(format!("[{other}]: unknown table")),
            }
        }
        config.shortcuts = shortcuts;
        config.search = search.unwrap_or_else(|| DEFAULT_SEARCH.to_string());
        config.preset = preset;
        config.keys = keys;
        config.home = home;
        config.view = view;
        config.view_set = view_set;
        config.audio = audio;
        config.fps = fps;
        config.images = images;
        config.blocks = blocks;
        config.bandwidth = bandwidth;
        config.profile = profile;
        config.sites = sites;
        config.adapt = adapt;
        config.transparent = transparent;
        config.theme = theme;
        config.stylesheet = stylesheet;
        config.history = history;
        config.restore = restore;
        config.agent = agent;
        Ok(config)
    }

    /// The most specific site table for `url`.
    #[doc(hidden)]
    pub fn site(&self, url: &str) -> Option<&Site> {
        self.sites
            .iter()
            .filter_map(|s| site_match(&s.pattern, url).map(|rank| (rank, s)))
            .max_by_key(|(rank, _)| *rank)
            .map(|(_, s)| s)
    }

    /// What the address bar should open for `input`: an address, a
    /// keyword's expansion, or a search, in that order. `url` is the page
    /// open now (for a site's own keyword); `bookmarks` adds theirs.
    pub fn destination(
        &self,
        input: &str,
        url: &str,
        bookmarks: &[crate::bookmarks::Bookmark],
    ) -> Destination {
        let input = input.trim();
        if input.is_empty() {
            return Destination::Url(self.home.clone().unwrap_or_else(|| "about:blank".into()));
        }
        if looks_like_address(input) {
            return Destination::Url(complete_address(input));
        }
        let (word, rest) = match input.split_once(char::is_whitespace) {
            Some((w, r)) => (w, r.trim()),
            None => (input, ""),
        };
        if let Some(site) = self.site(url)
            && site.keyword.as_deref() == Some(word)
            && !rest.is_empty()
            && let Some(host) = host(url)
        {
            let query = format!("site:{host} {rest}");
            return Destination::Search(self.search.replace("{}", &encode_query(&query)));
        }
        let expand = |shortcut: &Shortcut| match (&shortcut.template, rest.is_empty()) {
            (Some(template), false) => template.replace("{}", &encode_query(rest)),
            _ => shortcut.home.clone(),
        };
        if let Some(mark) = bookmarks
            .iter()
            .find(|b| b.keyword.as_deref() == Some(word))
        {
            let shortcut = Shortcut {
                template: mark.url.contains("{}").then(|| mark.url.clone()),
                home: if mark.url.contains("{}") {
                    template_home(&mark.url)
                } else {
                    mark.url.clone()
                },
            };
            return Destination::Keyword(expand(&shortcut));
        }
        if let Some(shortcut) = self.shortcuts.get(word) {
            return Destination::Keyword(expand(shortcut));
        }
        Destination::Search(self.search.replace("{}", &encode_query(input)))
    }
}

/// Where the address bar goes ([`Config::destination`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Destination {
    /// An address, completed (`docs.rs` is `https://docs.rs`).
    Url(String),
    /// A keyword's expansion: a shortcut's or a bookmark's.
    Keyword(String),
    /// A search with the configured engine.
    Search(String),
}

impl Destination {
    /// The address to open, whichever kind it is.
    pub fn url(&self) -> &str {
        match self {
            Destination::Url(u) | Destination::Keyword(u) | Destination::Search(u) => u,
        }
    }
}

fn valid_profile(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Parse a site key's value: an action id, `{ role, name, nth }`, or an
/// array of those.
fn parse_target(value: &toml::Value) -> Result<Target, String> {
    match value {
        toml::Value::String(id) => Ok(Target::Action(id.clone())),
        toml::Value::Table(t) => {
            let role = t.get("role").and_then(|v| v.as_str()).ok_or("needs role")?;
            let name = t.get("name").and_then(|v| v.as_str()).ok_or("needs name")?;
            let nth = match t.get("nth") {
                None => 1,
                Some(toml::Value::Integer(n)) if *n >= 1 => *n as usize,
                Some(_) => return Err("nth counts from 1".into()),
            };
            if let Some(other) = t
                .keys()
                .find(|k| !matches!(k.as_str(), "role" | "name" | "nth"))
            {
                // No selectors and no script: a role and a name only.
                return Err(format!("{other:?} is not role, name or nth"));
            }
            Ok(Target::Element {
                role: role.to_string(),
                name: name.to_string(),
                nth,
            })
        }
        toml::Value::Array(all) if !all.is_empty() => Ok(Target::Sequence(
            all.iter().map(parse_target).collect::<Result<_, _>>()?,
        )),
        _ => Err("expected an action id, { role, name } or a list of them".into()),
    }
}

fn parse_site(pattern: &str, table: &toml::Table, warn: &mut impl FnMut(String)) -> Site {
    let mut site = Site {
        pattern: pattern.to_string(),
        ..Site::default()
    };
    for (key, value) in table {
        let at = format!("site.{pattern:?}.{key}");
        match (key.as_str(), value) {
            ("view", toml::Value::String(v)) => match View::parse(v) {
                Some(v) => site.view = Some(v),
                None => warn(format!("{at}: {v:?} is not projection, reader or raster")),
            },
            ("images", toml::Value::Boolean(b)) => site.images = Some(*b),
            ("audio", toml::Value::Boolean(b)) => site.audio = Some(*b),
            ("fps", toml::Value::Integer(n)) if (1..=60).contains(n) => site.fps = Some(*n as u32),
            ("width", toml::Value::Integer(n)) if (20..=1000).contains(n) => {
                site.width = Some(*n as u16)
            }
            ("keyword", toml::Value::String(k)) if !k.contains(char::is_whitespace) => {
                site.keyword = Some(k.clone())
            }
            ("keys", toml::Value::Table(keys)) => {
                for (keys, target) in keys {
                    if rich_intuituive::interact::keymap::try_keys(keys).is_err() {
                        warn(format!("{at}.{keys:?}: not a key"));
                        continue;
                    }
                    match parse_target(target) {
                        Ok(target) => site.keys.push(SiteKey {
                            keys: keys.clone(),
                            target,
                        }),
                        Err(e) => warn(format!("{at}.{keys:?}: {e}")),
                    }
                }
            }
            _ => warn(format!("{at}: unknown key or value")),
        }
    }
    site
}

/// A target as a `toml_edit` value.
fn target_value(target: &Target) -> toml_edit::Value {
    match target {
        Target::Action(id) => toml_edit::Value::from(id.as_str()),
        Target::Element { role, name, nth } => {
            let mut table = toml_edit::InlineTable::new();
            table.insert("role", role.as_str().into());
            table.insert("name", name.as_str().into());
            if *nth > 1 {
                table.insert("nth", (*nth as i64).into());
            }
            toml_edit::Value::InlineTable(table)
        }
        Target::Sequence(all) => {
            let mut array = toml_edit::Array::new();
            for t in all {
                array.push(target_value(t));
            }
            toml_edit::Value::Array(array)
        }
    }
}

fn edit<T>(path: &Path, change: impl FnOnce(&mut toml_edit::DocumentMut) -> T) -> io::Result<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        io::Error::new(io::ErrorKind::InvalidData, e.to_string())
    })?;
    let out = change(&mut doc);
    rich_intuituive::state::write_atomic(path, doc.to_string().as_bytes())?;
    Ok(out)
}

/// The `[site."pattern".keys]` table of `doc`, made if missing.
fn site_keys<'d>(doc: &'d mut toml_edit::DocumentMut, pattern: &str) -> &'d mut toml_edit::Table {
    let site = doc
        .entry("site")
        .or_insert_with(|| {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            toml_edit::Item::Table(t)
        })
        .as_table_mut()
        .expect("[site] is a table");
    let table = site
        .entry(pattern)
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .expect("a site is a table");
    table
        .entry("keys")
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .expect("keys is a table")
}

/// Bind `keys` to `target` on the site `pattern`, in the config file at
/// `path`, keeping everything else in it as it is. Returns what the key
/// did on that site before, if anything.
#[doc(hidden)]
pub fn save_site_key(
    path: &Path,
    pattern: &str,
    keys: &str,
    target: &Target,
) -> io::Result<Option<String>> {
    edit(path, |doc| {
        let table = site_keys(doc, pattern);
        let mut value = target_value(target);
        match table.get_mut(keys) {
            // Replace the value in place: the key, and the comments around
            // it, stay as the user wrote them.
            Some(item) => {
                let before = item.to_string().trim().to_string();
                if let Some(old) = item.as_value() {
                    *value.decor_mut() = old.decor().clone();
                }
                *item = toml_edit::Item::Value(value);
                Some(before)
            }
            None => {
                table.insert(keys, toml_edit::Item::Value(value));
                None
            }
        }
    })
}

/// Set the adaptation `rule` (its name) on or off in the `[adapt]` table
/// of the config file at `path`, keeping everything else in it as it is:
/// a choice made with a key persists.
pub(crate) fn save_adapt(path: &Path, rule: &str, on: bool) -> io::Result<()> {
    edit(path, |doc| {
        let table = doc
            .entry("adapt")
            .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
            .as_table_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "[adapt] is not a table"))?;
        match table.get_mut(rule).and_then(toml_edit::Item::as_value_mut) {
            Some(value) => {
                let decor = value.decor().clone();
                *value = toml_edit::Value::from(on);
                *value.decor_mut() = decor;
            }
            None => {
                table.insert(rule, toml_edit::value(on));
            }
        }
        Ok(())
    })?
}

/// Remove `keys` from the site `pattern` in the file at `path`.
#[doc(hidden)]
pub fn remove_site_key(path: &Path, pattern: &str, keys: &str) -> io::Result<bool> {
    edit(path, |doc| {
        doc.get_mut("site")
            .and_then(|s| s.get_mut(pattern))
            .and_then(|s| s.get_mut("keys"))
            .and_then(|k| k.as_table_mut())
            .is_some_and(|k| k.remove(keys).is_some())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_expand_with_their_query_escaped() {
        let config = Config::default();
        let go = |input: &str| config.destination(input, "about:blank", &[]);
        assert_eq!(
            go("gh rs-rich & co"),
            Destination::Keyword("https://github.com/search?q=rs-rich+%26+co".into())
        );
        assert_eq!(go("gh"), Destination::Keyword("https://github.com".into()));
        assert_eq!(
            go("crates serde"),
            Destination::Keyword("https://crates.io/search?q=serde".into())
        );
    }

    #[test]
    fn the_address_bar_tries_an_address_then_a_keyword_then_a_search() {
        let config = Config::default();
        let go = |input: &str| config.destination(input, "about:blank", &[]);
        assert_eq!(
            go("docs.rs/serde"),
            Destination::Url("https://docs.rs/serde".into())
        );
        assert_eq!(
            go("https://gh.example"),
            Destination::Url("https://gh.example".into())
        );
        assert!(matches!(go("gh x"), Destination::Keyword(_)));
        assert_eq!(
            go("what is noctiluca"),
            Destination::Search("https://html.duckduckgo.com/html/?q=what+is+noctiluca".into())
        );
        // An unknown word is a search, not an address.
        assert!(matches!(go("noctiluca"), Destination::Search(_)));
    }

    #[test]
    fn the_config_overrides_and_removes_keywords_and_sets_the_search() {
        let config = Config::parse(
            r#"
            [shortcuts]
            gh = "https://gh.example/find?q={}"
            mdn = false
            wiki = { search = "https://w.example/s?q={}", home = "https://w.example/main" }
            home = "https://home.example"
            [search]
            url = "https://search.example/?q={}"
            "#,
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        let go = |input: &str| config.destination(input, "about:blank", &[]);
        assert_eq!(go("gh a b").url(), "https://gh.example/find?q=a+b");
        assert_eq!(go("gh").url(), "https://gh.example");
        assert_eq!(go("wiki").url(), "https://w.example/main");
        assert_eq!(go("home").url(), "https://home.example");
        assert_eq!(go("mdn fetch").url(), "https://search.example/?q=mdn+fetch");
    }

    #[test]
    fn unknown_keys_warn_and_the_rest_still_reads() {
        let config = Config::parse(
            r#"
            colour = "blue"
            [startup]
            view = "reader"
            zoom = 2
            [media]
            audio = true
            images = "kitty"
            fps = 12
            [keys]
            preset = "plain"
            hints = "ctrl+g"
            [profile]
            name = "work"
            [nonsense]
            "#,
        )
        .unwrap();
        assert_eq!(config.view, View::Reader);
        assert!(config.audio);
        assert_eq!((config.images, config.fps), (Images::Kitty, 12));
        assert_eq!(
            parse_bytes(&toml::Value::String("512K".into())),
            Some(512 * 1024)
        );
        assert_eq!(
            parse_bytes(&toml::Value::String("4M".into())),
            Some(4 << 20)
        );
        assert_eq!(parse_bytes(&toml::Value::Integer(50_000)), Some(50_000));
        assert_eq!(parse_bytes(&toml::Value::String("fast".into())), None);
        assert_eq!(parse_bytes(&toml::Value::Integer(10)), None);
        assert_eq!(config.preset, Preset::Plain);
        assert_eq!(config.keys, [("hints".to_string(), "ctrl+g".to_string())]);
        assert_eq!(config.profile.as_deref(), Some("work"));
        assert_eq!(
            config.warnings,
            [
                "colour: expected a table",
                "startup.zoom: unknown key",
                "[nonsense]: unknown table"
            ]
        );
        assert!(Config::parse("[startup").is_err());
    }

    #[test]
    fn the_most_specific_site_wins() {
        let config = Config::parse(
            r#"
            [site."*.example.com"]
            view = "raster"
            [site."docs.example.com"]
            view = "reader"
            [site."https://docs.example.com/api/"]
            view = "projection"
            [site."*.docs.example.com"]
            images = false
            "#,
        )
        .unwrap();
        let view = |url: &str| config.site(url).and_then(|s| s.view);
        assert_eq!(
            view("https://docs.example.com/api/x"),
            Some(View::Projection)
        );
        assert_eq!(view("https://docs.example.com/guide"), Some(View::Reader));
        assert_eq!(view("https://www.example.com/"), Some(View::Raster));
        assert_eq!(view("https://example.com/"), Some(View::Raster));
        assert_eq!(view("https://example.org/"), None);
        assert_eq!(
            site_match("*.example.com", "https://evil-example.com/"),
            None
        );
        assert_eq!(
            site_match("github.com", "https://GitHub.com/x"),
            Some((2, 10))
        );
    }

    #[test]
    fn site_keys_bind_actions_elements_and_sequences_never_script() {
        let config = Config::parse(
            r##"
            [site."github.com"]
            keyword = "s"
            [site."github.com".keys]
            n = "scroll.down"
            "]" = { role = "link", name = "Next page" }
            x = [ "back", { role = "button", name = "Close", nth = 2 } ]
            y = { selector = "#evil" }
            z = { role = "button", name = "A", script = "alert(1)" }
            "##,
        )
        .unwrap();
        let site = config.site("https://github.com/rs").unwrap();
        assert_eq!(site.keys.len(), 3);
        assert_eq!(site.keys[0].target, Target::Action("scroll.down".into()));
        assert_eq!(
            site.keys[2].target.describe(),
            "back, then button \"Close\" (match 2)"
        );
        assert_eq!(config.warnings.len(), 2, "{:?}", config.warnings);
        assert_eq!(
            config
                .destination("s noctiluca", "https://github.com/rs", &[])
                .url(),
            "https://html.duckduckgo.com/html/?q=site%3Agithub.com+noctiluca"
        );
    }

    #[test]
    fn an_absolute_xdg_directory_wins_and_a_move_is_said_once() {
        let root = std::env::temp_dir().join(format!("noctiluca-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let platform = root.join("platform/noctiluca");
        let xdg = root.join("xdg");
        // No variable: the platform's place.
        assert_eq!(
            dir_of(Some(platform.clone()), None),
            Some(Dir {
                dir: platform.clone(),
                moved_to: None
            })
        );
        // A relative one is ignored.
        assert_eq!(
            dir_of(Some(platform.clone()), Some(PathBuf::from("rel"))).map(|d| d.dir),
            Some(platform.clone())
        );
        // An absolute one wins; the old place is empty, so nothing moves.
        assert_eq!(
            dir_of(Some(platform.clone()), Some(xdg.clone())),
            Some(Dir {
                dir: xdg.join("noctiluca"),
                moved_to: None
            })
        );
        // The old place holds files and the new one is missing: used this
        // once, and the move said.
        std::fs::create_dir_all(&platform).unwrap();
        std::fs::write(platform.join("bookmarks.toml"), "").unwrap();
        assert_eq!(
            dir_of(Some(platform.clone()), Some(xdg.clone())),
            Some(Dir {
                dir: platform.clone(),
                moved_to: Some(xdg.join("noctiluca"))
            })
        );
        std::fs::create_dir_all(xdg.join("noctiluca")).unwrap();
        assert_eq!(
            dir_of(Some(platform.clone()), Some(xdg.clone())).map(|d| d.dir),
            Some(xdg.join("noctiluca"))
        );
        // No home and no variable: none, never a shared directory.
        assert_eq!(dir_of(None, None), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn agent_schemes_are_scheme_names() {
        let config =
            Config::parse("[agent]\nschemes = [\"file\", \"Chrome\", \"no way\", 3]\n").unwrap();
        assert_eq!(config.agent.schemes, ["file", "chrome"]);
        assert_eq!(config.warnings.len(), 2, "{:?}", config.warnings);
    }

    #[test]
    fn a_config_over_its_limit_is_refused() {
        let path = std::env::temp_dir().join(format!("noctiluca-big-{}.toml", std::process::id()));
        std::fs::write(&path, vec![b'#'; MAX_CONFIG as usize + 1]).unwrap();
        let error = Config::load(Some(&path)).unwrap_err();
        assert!(matches!(error, Error::Config { .. }), "{error:?}");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn the_sample_config_reads_without_a_warning() {
        let config = Config::parse(include_str!("../config.sample.toml")).unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert_eq!(
            config.site("https://github.com/x").and_then(|s| s.view),
            Some(View::Reader)
        );
        assert!(config.shortcuts.contains_key("wiki"));
        // The sample spells out the defaults.
        assert_eq!(config.adapt, Adapt::default());
        assert_eq!(config.theme(), Some("auto"));
    }

    #[test]
    fn the_look_is_a_theme_that_exists_and_a_stylesheet() {
        let config =
            Config::parse("[look]\ntheme = \"tide-light\"\nstylesheet = \"/a/my.css\"\n").unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert_eq!(config.theme(), Some("tide-light"));
        assert_eq!(config.stylesheet(), Some(PathBuf::from("/a/my.css")));
        assert_eq!(
            sheet_path(Path::new("my.css"), Some(Path::new("/c"))),
            Path::new("/c/my.css")
        );
        let config = Config::parse("[look]\ntheme = \"no-such\"\nfont = 1\n").unwrap();
        assert_eq!(config.theme(), None);
        assert_eq!(config.warnings.len(), 2, "{:?}", config.warnings);
        assert!(config.warnings.iter().any(|w| w.contains("look.theme")));
    }

    #[test]
    fn the_agent_table_turns_the_socket_on_and_names_where_ctrl_g_sends() {
        let config = Config::parse(
            "[agent]\ncontrol = true\nread_only = true\nsend = \"pane:%3\"\n[startup]\nview = \"pixels\"\n",
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert!(config.agent.control && config.agent.read_only);
        assert_eq!(config.agent.send, SendTo::Pane("%3".into()));
        assert_eq!(config.view, View::Pixels);
        assert_eq!(SendTo::parse("pane"), Some(SendTo::Neighbor));
        assert_eq!(SendTo::parse("pane:"), None);
        let config = Config::parse("[agent]\nsend = \"mail\"\n").unwrap();
        assert!(config.warnings[0].contains("agent.send"));
        assert_eq!(Config::default().agent, Agent::default());
    }

    #[test]
    fn a_saved_site_key_keeps_the_users_comments() {
        let dir = std::env::temp_dir().join(format!("noctiluca-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            "# My browser.\n[startup]\nview = \"reader\" # always\n\n[site.\"github.com\".keys]\n# next\nn = \"scroll.down\"\n",
        )
        .unwrap();
        let target = Target::Element {
            role: "button".into(),
            name: "Next page".into(),
            nth: 1,
        };
        assert_eq!(
            save_site_key(&path, "github.com", "]", &target).unwrap(),
            None
        );
        let before =
            save_site_key(&path, "github.com", "n", &Target::Action("back".into())).unwrap();
        assert_eq!(before.as_deref(), Some("\"scroll.down\""));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# My browser.\n"), "{text}");
        assert!(text.contains("view = \"reader\" # always"), "{text}");
        assert!(text.contains("# next\n"), "{text}");
        assert!(
            text.contains("\"]\" = { role = \"button\", name = \"Next page\" }"),
            "{text}"
        );
        let config = Config::parse(&text).unwrap();
        let site = config.site("https://github.com/").unwrap();
        assert_eq!(site.keys.len(), 2);
        assert!(remove_site_key(&path, "github.com", "]").unwrap());
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("Next page")
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
