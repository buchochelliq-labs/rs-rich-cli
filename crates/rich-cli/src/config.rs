//! CLI-only TOML configuration and read-only inspection.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use toml::Value;

type Settings = BTreeMap<String, Value>;
type ThemeStyles = BTreeMap<String, String>;

#[derive(Default)]
struct Configuration {
    /// The `[defaults]` table with the selected profile applied.
    settings: Settings,
    themes: BTreeMap<String, ThemeStyles>,
    /// Each file's `[defaults]` table, lowest precedence first, for
    /// `config explain`.
    files: Vec<(PathBuf, Settings)>,
    /// Unknown keys and invalid values that were skipped, one entry per
    /// file (see [`Reading`]).
    ignored: Vec<String>,
    /// Other warnings: a project file that was skipped whole.
    warnings: Vec<String>,
    /// The applied profile's name and table, for `config explain`.
    profile: Option<(String, Settings)>,
    /// Set when a working-directory `rich.toml` asked for `no_color = false`
    /// while `NO_COLOR` is set, and was ignored (see `load`).
    ignored_color: bool,
    /// Set when a working-directory `rich.toml` named a `theme_file`, which
    /// was ignored (see `load`).
    ignored_theme_file: bool,
    /// Set when a working-directory `rich.toml` asked for `sanitize = false`,
    /// which was ignored (see `load`).
    ignored_sanitize: bool,
    /// Set when a working-directory `rich.toml` asked for
    /// `mermaid_backend = "mmdc"`, which was ignored (see `load`).
    ignored_mmdc: bool,
    /// Set when a working-directory `rich.toml` asked for
    /// `dot_backend = "graphviz"`, which was ignored (see `load`).
    ignored_graphviz: bool,
    /// Set when a working-directory `rich.toml` listed `plugins`, which were
    /// ignored (see `load`).
    ignored_plugins: bool,
    /// Set when a working-directory `rich.toml` asked for
    /// `micro_project = true`, which was ignored (see `load`).
    ignored_micro_project: bool,
    /// The [`EXPORT_KEYS`] a working-directory `rich.toml` set, which were
    /// ignored (see `load`).
    ignored_export: Vec<&'static str>,
    /// Set when a working-directory `rich.toml` asked for files to be
    /// overwritten (`overwrite` or `collision`), which was ignored (see
    /// `load`).
    ignored_overwrite: bool,
}

pub(crate) fn validate_theme_name(name: &str) -> Result<(), String> {
    if name
        .bytes()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    {
        Ok(())
    } else {
        Err(format!(
            "invalid theme or style name {name:?}: expected letters, digits, underscores, dots or hyphens"
        ))
    }
}

pub(crate) fn validate_theme_binding(name: &str, style: &str) -> Result<(), String> {
    validate_theme_name(name)?;
    rich::Style::parse(style)
        .map(|_| ())
        .map_err(|e| format!("invalid style for {name:?}: {e}"))
}

#[derive(Debug, Clone)]
pub(crate) struct ConfigRoots {
    pub home: Option<PathBuf>,
    pub cwd: PathBuf,
    /// Whether `NO_COLOR` is set and non-empty.
    pub no_color_env: bool,
    /// The user's `rich` configuration directory, when the environment
    /// says where it is (see [`user_config_dir`]); `None` means
    /// `<home>/.config/rich`.
    pub config_dir: Option<PathBuf>,
}

impl ConfigRoots {
    /// The user's `rich` configuration directory: the config file and the
    /// micro assets' user layer are in it.
    pub(crate) fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir
            .clone()
            .or_else(|| self.home.as_ref().map(|home| legacy_config_dir(home)))
    }
}

impl Default for ConfigRoots {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        Self {
            config_dir: process_config_dir(home.as_deref()),
            home,
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            no_color_env: std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()),
        }
    }
}

/// `<home>/.config/rich`: the configuration directory where
/// `XDG_CONFIG_HOME` does not say otherwise.
fn legacy_config_dir(home: &std::path::Path) -> PathBuf {
    home.join(".config").join("rich")
}

/// Where the user's `rich` configuration is, and what to tell the user.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UserConfigDir {
    /// The directory to read this run.
    pub dir: PathBuf,
    /// Set when `XDG_CONFIG_HOME` moved the directory, the old one holds
    /// files and the new one does not exist yet: the new directory, which
    /// is created after `dir` (the old one) is read this once.
    pub moved_to: Option<PathBuf>,
}

/// The user's `rich` configuration directory, for the config file and for
/// rs-rich-micro's user layer alike: `$XDG_CONFIG_HOME/rich` when
/// `XDG_CONFIG_HOME` is an absolute path (a relative one is ignored, as the
/// XDG specification says), else `<home>/.config/rich`.
///
/// Moving it is announced once: when `XDG_CONFIG_HOME` names another
/// directory, the old one holds files and the new one does not exist, the
/// old one is read this once (`moved_to` says where to move them), and the
/// caller creates the new one, so later runs read it.
pub(crate) fn user_config_dir(
    home: Option<&std::path::Path>,
    xdg_config_home: Option<&std::ffi::OsStr>,
) -> Option<UserConfigDir> {
    let legacy = home.map(legacy_config_dir);
    let xdg = xdg_config_home
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("rich"));
    let Some(new) = xdg else {
        return legacy.map(|dir| UserConfigDir {
            dir,
            moved_to: None,
        });
    };
    if let Some(old) = legacy
        && old != new
        && std::fs::symlink_metadata(&new).is_err()
        && std::fs::read_dir(&old).is_ok_and(|mut entries| entries.next().is_some())
    {
        return Some(UserConfigDir {
            dir: old,
            moved_to: Some(new),
        });
    }
    Some(UserConfigDir {
        dir: new,
        moved_to: None,
    })
}

/// [`user_config_dir`] for this process, worked out once: the notice of a
/// move is printed once, and the new directory made.
fn process_config_dir(home: Option<&std::path::Path>) -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let found = user_config_dir(home, std::env::var_os("XDG_CONFIG_HOME").as_deref())?;
        if let Some(new) = &found.moved_to {
            crate::report::notice(
                crate::report::Level::Note,
                format!(
                    "XDG_CONFIG_HOME is set, so rich's configuration and micro assets are now \
                     read from {}; {} still holds them and was read this once: move its files \
                     there",
                    super::controls::shown(&new.display().to_string()),
                    super::controls::shown(&found.dir.display().to_string()),
                ),
            );
            let _ = std::fs::create_dir_all(new);
        }
        Some(found.dir)
    })
    .clone()
}

#[derive(Default)]
struct Arguments {
    cleaned: Vec<String>,
    path: Option<PathBuf>,
    profile: Option<String>,
    theme: Option<String>,
    disabled: bool,
}

/// Whether `arg` is an option that takes a value, in the config layer's view
/// (`VALUE_OPTIONS` and a few more).
pub(crate) fn takes_value_option(arg: &str) -> bool {
    takes_value(arg)
}

fn takes_value(arg: &str) -> bool {
    super::VALUE_OPTIONS.contains(&arg)
        || matches!(
            arg,
            "--image-anchor"
                | "--interval"
                | "--theme-style"
                | "--image-color"
                | "--image-dither"
                | "--image-color-distance"
        )
}

fn arguments(args: &[String]) -> Result<Arguments, String> {
    let mut result = Arguments::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--" => {
                result.cleaned.push(arg.clone());
                result.cleaned.extend(iter.cloned());
                break;
            }
            "--no-config" => result.disabled = true,
            "--config" | "--profile" | "--theme" => {
                let value = iter
                    .next()
                    .ok_or_else(|| format!("{arg} requires a value"))?;
                if arg == "--config" {
                    result.path = Some(PathBuf::from(value));
                } else if arg == "--theme" {
                    validate_theme_name(value)?;
                    result.theme = Some(value.clone());
                } else {
                    result.profile = Some(value.clone());
                }
            }
            _ => {
                result.cleaned.push(arg.clone());
                if takes_value(arg) {
                    let value = iter
                        .next()
                        .ok_or_else(|| format!("{arg} requires a value"))?;
                    result.cleaned.push(value.clone());
                }
            }
        }
    }
    Ok(result)
}

fn boolean_flags(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "pager" => ("--pager", "--no-pager"),
        "auto_pager" => ("--auto-pager", "--no-auto-pager"),
        "no_color" => ("--no-color", "--color"),
        "batch" => ("--batch", "--no-batch"),
        "image_flip_horizontal" => ("--image-flip-horizontal", "--no-image-flip-horizontal"),
        "image_flip_vertical" => ("--image-flip-vertical", "--no-image-flip-vertical"),
        "image_grayscale" => ("--image-grayscale", "--no-image-grayscale"),
        "batch_preserve_dirs" => ("--batch-preserve-dirs", "--no-batch-preserve-dirs"),
        "continue_on_error" => ("--continue-on-error", "--no-continue-on-error"),
        "overwrite" => ("--overwrite", "--no-overwrite"),
        "watch" => ("--watch", "--no-watch"),
        "watch_cache" => ("--watch-cache", "--no-watch-cache"),
        "watch_poll" => ("--watch-poll", "--no-watch-poll"),
        "watch_exit_on_error" => ("--watch-exit-on-error", "--no-watch-exit-on-error"),
        "sanitize" => ("--sanitize", "--no-sanitize"),
        "progress" => ("--progress", "--no-progress"),
        "micro_project" => ("--micro-project", "--no-micro-project"),
        _ => return None,
    })
}

const BOOLEAN_KEYS: &[&str] = &[
    "image_flip_horizontal",
    "image_flip_vertical",
    "image_grayscale",
    "batch_preserve_dirs",
    "pager",
    "auto_pager",
    "no_color",
    "batch",
    "continue_on_error",
    "overwrite",
    "watch",
    "watch_cache",
    "watch_poll",
    "watch_exit_on_error",
    "sanitize",
    "progress",
    "micro_project",
];
const VALUE_KEYS: &[&str] = &[
    "image_rotate",
    "batch_input_root",
    "batch_name_template",
    "width",
    "height",
    "jobs",
    "watch_interval",
    "watch_debounce",
    "export_html",
    "export_svg",
    "panel",
    "padding",
    "collision",
    "image_fit",
    "image_anchor",
    "image_background",
    "image_color",
    "image_dither",
    "image_color_distance",
    "image_max_width",
    "image_max_height",
    "image_brightness",
    "image_contrast",
    "image_gamma",
    "log_presentation",
    "format",
    "theme_file",
    "mermaid_backend",
    "dot_backend",
    "highlighter",
    "code_theme",
    "plugins",
];

pub(crate) fn validate_value(key: &str, value: &Value) -> Result<(), String> {
    // `[[rules]]` tables, as `--rules` files hold them; the error names the
    // table (`rules[1]: unknown op `like``).
    if key == "rules" {
        return super::style_rules::config_specs(value).map(|_| ());
    }
    let valid = if boolean_flags(key).is_some() {
        value.is_bool()
    } else {
        match key {
            "image_rotate" => value
                .as_integer()
                .is_some_and(|v| matches!(v, 0 | 90 | 180 | 270)),
            "width" | "height" | "jobs" | "image_max_width" | "image_max_height" => value
                .as_integer()
                .is_some_and(|v| v > 0 && usize::try_from(v).is_ok()),
            "watch_interval" => value
                .as_float()
                .or_else(|| value.as_integer().map(|v| v as f64))
                .is_some_and(|v| v.is_finite() && v > 0.0),
            "watch_debounce" => value
                .as_float()
                .or_else(|| value.as_integer().map(|v| v as f64))
                .is_some_and(|v| v.is_finite() && (0.0..=3600.0).contains(&v)),
            "mode" => value.as_str().is_some_and(|v| {
                matches!(
                    v,
                    "print"
                        | "markdown"
                        | "rst"
                        | "org"
                        | "asciidoc"
                        | "man"
                        | "json"
                        | "syntax"
                        | "csv"
                        | "ipynb"
                        | "jsonl"
                        | "log"
                        | "rule"
                        | "image"
                        | "gif"
                        | "diff"
                        | "inspect"
                        | "ansi"
                )
            }),
            "collision" => value
                .as_str()
                .is_some_and(|v| matches!(v, "error" | "overwrite" | "suffix")),
            "theme" => value
                .as_str()
                .is_some_and(|v| validate_theme_name(v).is_ok()),
            "log_presentation" => value
                .as_str()
                .is_some_and(|v| matches!(v, "plain" | "rich")),
            "mermaid_backend" => value
                .as_str()
                .is_some_and(|v| matches!(v, "text" | "mmdc" | "off")),
            "dot_backend" => value
                .as_str()
                .is_some_and(|v| matches!(v, "text" | "graphviz" | "off")),
            // A choice among the engines compiled in, so a project's
            // `rich.toml` may set it; the name is checked when rich runs, with
            // the choices in the error.
            "highlighter" | "code_theme" => value.as_str().is_some_and(|v| !v.is_empty()),
            "format" => value.as_str().is_some_and(|v| {
                crate::inspect::InputFormat::parse(v).is_ok()
                    || crate::documents::format_mode(v).is_some()
            }),
            "image_color" => value
                .as_str()
                .is_some_and(|v| matches!(v, "truecolor" | "ansi256" | "ansi16" | "grayscale")),
            "image_brightness" | "image_contrast" => value
                .as_float()
                .or_else(|| value.as_integer().map(|v| v as f64))
                .is_some_and(|v| v.is_finite() && v >= 0.0),
            "image_gamma" => value
                .as_float()
                .or_else(|| value.as_integer().map(|v| v as f64))
                .is_some_and(|v| v.is_finite() && v > 0.0),
            "image_dither" => value
                .as_str()
                .is_some_and(|v| matches!(v, "none" | "floyd-steinberg" | "bayer4x4" | "atkinson")),
            "image_color_distance" => value.as_str().is_some_and(|v| matches!(v, "rgb" | "oklab")),
            "image_fit" => value
                .as_str()
                .is_some_and(|v| matches!(v, "contain" | "cover" | "stretch" | "native")),
            "image_anchor" => value.as_str().is_some_and(|v| {
                matches!(
                    v,
                    "top-left"
                        | "top"
                        | "top-right"
                        | "left"
                        | "center"
                        | "right"
                        | "bottom-left"
                        | "bottom"
                        | "bottom-right"
                )
            }),
            "image_background" => value
                .as_str()
                .is_some_and(|v| super::ImageBackdrop::parse(v).is_some()),
            "panel" => value.as_str().is_some_and(|v| super::parse_box(v).is_ok()),
            "padding" => value.as_str().is_some_and(|v| {
                let parts: Vec<_> = v.split(',').collect();
                matches!(parts.len(), 1 | 2 | 4)
                    && parts.iter().all(|p| p.trim().parse::<usize>().is_ok())
            }),
            "theme_file" => value.as_str().is_some_and(|v| !v.is_empty()),
            // Runtime plugin files, loaded in this order.
            "plugins" => value.as_array().is_some_and(|paths| {
                paths
                    .iter()
                    .all(|path| path.as_str().is_some_and(|p| !p.is_empty()))
            }),
            "export_html" | "export_svg" | "batch_input_root" | "batch_name_template" => {
                value.is_str()
            }
            _ => return Err(format!("unknown key {key:?}")),
        }
    };
    if valid {
        Ok(())
    } else {
        Err(format!("invalid type or value for {key:?}: {value}"))
    }
}

/// The settings and tables one config file holds, checked, before they are
/// layered with the other files and a profile applied.
#[derive(Default)]
struct FileConfig {
    defaults: Settings,
    profiles: BTreeMap<String, Settings>,
    themes: BTreeMap<String, ThemeStyles>,
}

/// How a config file's unknown keys and invalid values are handled: an error
/// (`rich config validate`), or skipped and listed in `ignored` (every other
/// command, so a config written for a later rich still loads; #963 item 5).
struct Reading<'a> {
    strict: bool,
    ignored: &'a mut Vec<String>,
}

impl Reading<'_> {
    /// `Err(problem)` when strict, else `problem` is listed and `Ok`.
    fn skip(&mut self, problem: String) -> Result<(), String> {
        if self.strict {
            Err(problem)
        } else {
            self.ignored.push(problem);
            Ok(())
        }
    }
}

fn section(value: &Value, name: &str, reading: &mut Reading) -> Result<Settings, String> {
    let Some(table) = value.as_table() else {
        reading.skip(format!("{name} must be a table"))?;
        return Ok(Settings::new());
    };
    let mut settings = Settings::new();
    for (key, value) in table {
        match validate_value(key, value) {
            Ok(()) => {
                settings.insert(key.clone(), value.clone());
            }
            Err(e) => reading.skip(format!("{name}.{e}"))?,
        }
    }
    // A TOML table has no flag order. Prefer the specific automatic paging and
    // collision policy keys when both forms occur in the same layer.
    if settings.get("auto_pager").and_then(Value::as_bool) == Some(true) {
        settings.insert("pager".into(), Value::Boolean(false));
    } else if settings.contains_key("pager") {
        settings.insert("auto_pager".into(), Value::Boolean(false));
    }
    if let Some(policy) = settings.get("collision").and_then(Value::as_str) {
        settings.insert("overwrite".into(), Value::Boolean(policy == "overwrite"));
    } else if let Some(overwrite) = settings.get("overwrite").and_then(Value::as_bool) {
        settings.insert(
            "collision".into(),
            Value::String(if overwrite { "overwrite" } else { "error" }.into()),
        );
    }
    Ok(settings)
}

/// The schema version this rich reads. A file with a higher `version` is
/// refused whole: it needs a newer rich.
const SCHEMA_VERSION: i64 = 1;

/// One config file's text, checked. A TOML error, a `version` other than 1
/// and a profile defined twice are errors in every mode; unknown keys and
/// invalid values follow `reading`.
fn decode_file(text: &str, reading: &mut Reading) -> Result<FileConfig, String> {
    let document: Value = toml::from_str(text).map_err(|e| e.to_string())?;
    let table = document.as_table().ok_or("configuration must be a table")?;
    if let Some(version) = table.get("version") {
        match version.as_integer() {
            Some(SCHEMA_VERSION) => {}
            Some(newer) if newer > SCHEMA_VERSION => {
                return Err(format!(
                    "version {newer} needs a newer rich (this one reads version {SCHEMA_VERSION})"
                ));
            }
            _ => return Err(format!("version must be integer {SCHEMA_VERSION}")),
        }
    }
    let mut file = FileConfig::default();
    for (key, value) in table {
        match key.as_str() {
            "version" => {}
            "defaults" => file.defaults = section(value, "defaults", reading)?,
            "themes" => {
                let Some(themes) = value.as_table() else {
                    reading.skip("themes must be a table".into())?;
                    continue;
                };
                for (name, bindings) in themes {
                    if let Err(e) = validate_theme_name(name) {
                        reading.skip(format!("themes: {e}"))?;
                        continue;
                    }
                    let Some(bindings) = bindings.as_table() else {
                        reading.skip(format!("themes.{name} must be a table"))?;
                        continue;
                    };
                    let mut styles = ThemeStyles::new();
                    for (style_name, style) in bindings {
                        let Some(style) = style.as_str() else {
                            reading.skip(format!(
                                "themes.{name}.{style_name} must be a style string"
                            ))?;
                            continue;
                        };
                        match validate_theme_binding(style_name, style) {
                            Ok(()) => {
                                styles.insert(style_name.clone(), style.into());
                            }
                            Err(e) => reading.skip(format!("themes.{name}: {e}"))?,
                        }
                    }
                    file.themes.insert(name.clone(), styles);
                }
            }
            "profile" | "profiles" => {
                let Some(profiles) = value.as_table() else {
                    reading.skip(format!("{key} must be a table"))?;
                    continue;
                };
                for (name, settings) in profiles {
                    let settings = section(settings, &format!("{key}.{name}"), reading)?;
                    if file.profiles.insert(name.clone(), settings).is_some() {
                        return Err(format!(
                            "duplicate profile {name:?} in profile and profiles"
                        ));
                    }
                }
            }
            _ => reading.skip(format!("unknown key {key:?}"))?,
        }
    }
    Ok(file)
}

/// `layer` on top of `settings`: its keys replace the ones below, except
/// `rules`, which add up (the lower layer's first).
fn apply_layer(settings: &mut Settings, layer: &Settings) {
    let rules = match (settings.get("rules"), layer.get("rules")) {
        (Some(Value::Array(base)), Some(Value::Array(more))) => {
            Some(Value::Array(base.iter().chain(more).cloned().collect()))
        }
        _ => None,
    };
    settings.extend(layer.clone());
    if let Some(rules) = rules {
        settings.insert("rules".into(), rules);
    }
}

/// The files, lowest precedence first (the user's, then the project's), as
/// one configuration with the `selected` profile applied: each file's
/// `[defaults]` on top of the one before, then the profile (its tables from
/// every file, in the same order). A theme defined in a later file replaces
/// one of the same name.
fn combine(
    files: Vec<(PathBuf, FileConfig)>,
    selected: Option<&str>,
    reading: &mut Reading,
) -> Result<Configuration, String> {
    let mut defaults = Settings::new();
    let mut profiles: BTreeMap<String, Settings> = BTreeMap::new();
    let mut themes = BTreeMap::new();
    let mut layers = Vec::new();
    for (path, file) in files {
        apply_layer(&mut defaults, &file.defaults);
        for (name, settings) in file.profiles {
            apply_layer(profiles.entry(name).or_default(), &settings);
        }
        themes.extend(file.themes);
        layers.push((path, file.defaults));
    }
    // Validate references in every layer, including profiles not selected now.
    for (label, settings) in std::iter::once(("defaults".to_string(), &mut defaults)).chain(
        profiles
            .iter_mut()
            .map(|(name, settings)| (format!("profile {name}"), settings)),
    ) {
        if let Some(name) = settings.get("theme").and_then(Value::as_str)
            && !themes.contains_key(name)
        {
            reading.skip(format!("{label}: unknown theme {name:?}"))?;
            settings.remove("theme");
        }
    }
    for (_, settings) in &mut layers {
        if let Some(name) = settings.get("theme").and_then(Value::as_str)
            && !themes.contains_key(name)
        {
            settings.remove("theme");
        }
    }
    let name = selected.unwrap_or("default");
    let mut applied = None;
    if let Some(profile) = profiles.remove(name) {
        // Rules add up: the defaults' first, then the profile's (and the
        // command line's after both).
        apply_layer(&mut defaults, &profile);
        applied = Some((name.to_string(), profile));
    } else if selected.is_some() {
        return Err(format!("unknown profile {name:?}"));
    }
    Ok(Configuration {
        settings: defaults,
        themes,
        files: layers,
        profile: applied,
        ..Configuration::default()
    })
}

/// One file's text, checked and with its profile applied, as a strict read
/// (`rich config validate`) sees it.
#[cfg(test)]
fn decode_configuration(text: &str, selected: Option<&str>) -> Result<Configuration, String> {
    let mut ignored = Vec::new();
    let mut reading = Reading {
        strict: true,
        ignored: &mut ignored,
    };
    let file = decode_file(text, &mut reading)?;
    combine(vec![(PathBuf::new(), file)], selected, &mut reading)
}

#[cfg(test)]
fn decode(text: &str, selected: Option<&str>) -> Result<Settings, String> {
    decode_configuration(text, selected).map(|configuration| configuration.settings)
}

/// One file's text read as `rich` reads a config (not strictly): the
/// warnings it gives, or its error. For the fuzz target.
pub(crate) fn parse_text(text: &str) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    let mut reading = Reading {
        strict: false,
        ignored: &mut problems,
    };
    let file = decode_file(text, &mut reading)?;
    let profiles: Vec<String> = file.profiles.keys().cloned().collect();
    combine(vec![(PathBuf::new(), file)], None, &mut reading)?;
    // Every profile selects too (its warnings are the ones above).
    let mut again = Vec::new();
    let mut reading = Reading {
        strict: false,
        ignored: &mut again,
    };
    for name in profiles {
        let file = decode_file(text, &mut reading)?;
        combine(vec![(PathBuf::new(), file)], Some(&name), &mut reading)?;
    }
    Ok(problems)
}

/// A config file's text, at most [`CONFIG_FILE_LIMIT`] bytes.
fn read_config(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(CONFIG_FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > CONFIG_FILE_LIMIT {
        return Err(format!(
            "larger than {}, the most a config file may hold",
            super::controls::size(CONFIG_FILE_LIMIT)
        ));
    }
    String::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_string())
}

/// The largest config file read, as theme files are capped
/// (`controls::THEME_FILE_LIMIT`).
pub(crate) const CONFIG_FILE_LIMIT: u64 = super::controls::THEME_FILE_LIMIT;

/// A working-directory `rich.toml` belongs to whatever project the user is
/// in, not to the user: drop what it may not set, in its `[defaults]` and
/// every profile, and say what was dropped.
fn restrict_project(file: &mut FileConfig, roots: &ConfigRoots, configuration: &mut Configuration) {
    // It may turn colour off but not back on against `NO_COLOR`. The user's
    // own config (`~/.config/rich`, or a file named with `--config`) still
    // can, as the NO_COLOR convention allows, and so can `--color`.
    if roots.no_color_env {
        for table in std::iter::once(&mut file.defaults).chain(file.profiles.values_mut()) {
            if table.get("no_color") == Some(&Value::Boolean(false)) {
                table.remove("no_color");
                configuration.ignored_color = true;
            }
        }
    }
    // For the same reason it may not name a file for every command to read
    // (`theme_file`: a FIFO hangs every run) or to write (`export_html`,
    // `export_svg`: any path the user can write; `batch_name_template`: the
    // names in it), nor have files that exist overwritten (`overwrite = true`,
    // `collision = "overwrite"`), nor turn off the sanitizing
    // `rich view` and `rich diff` do by default, nor start a browser for every
    // Markdown document (`mermaid_backend = "mmdc"`), nor run Graphviz's
    // `dot` (`dot_backend = "graphviz"`), nor load a plugin, which runs its
    // code (`plugins`), nor trust its own micro assets.
    for table in std::iter::once(&mut file.defaults).chain(file.profiles.values_mut()) {
        configuration.ignored_theme_file |= table.remove("theme_file").is_some();
        if table.get("sanitize") == Some(&Value::Boolean(false)) {
            table.remove("sanitize");
            configuration.ignored_sanitize = true;
        }
        if table.get("mermaid_backend").and_then(Value::as_str) == Some("mmdc") {
            table.remove("mermaid_backend");
            configuration.ignored_mmdc = true;
        }
        if table.get("dot_backend").and_then(Value::as_str) == Some("graphviz") {
            table.remove("dot_backend");
            configuration.ignored_graphviz = true;
        }
        configuration.ignored_plugins |= table.remove("plugins").is_some();
        if table.get("micro_project") == Some(&Value::Boolean(true)) {
            table.remove("micro_project");
            configuration.ignored_micro_project = true;
        }
        // One policy, two keys: `section` keeps them in step.
        if table.get("overwrite").and_then(Value::as_bool) == Some(true) {
            table.remove("overwrite");
            configuration.ignored_overwrite = true;
        }
        if table.get("collision").and_then(Value::as_str) == Some("overwrite") {
            table.remove("collision");
            configuration.ignored_overwrite = true;
        }
        for key in EXPORT_KEYS {
            if table.remove(*key).is_some() && !configuration.ignored_export.contains(key) {
                configuration.ignored_export.push(*key);
            }
        }
    }
    configuration.ignored_export.sort_unstable();
}

/// Drop a working-directory `rich.toml`'s `code_theme`, `highlighter` or
/// both when this build does not have what they name, or not together, so
/// the user's apply: `Some` with the reason. A name that is still wrong
/// without them is the user's, and is left for the command to refuse.
fn drop_unknown_highlighting(
    files: &mut [(PathBuf, FileConfig)],
    profile: &str,
    overrides: &Settings,
) -> Option<String> {
    const KEYS: [&str; 2] = ["code_theme", "highlighter"];
    // Every file but the last (the project's) is the user's.
    let last = files.len().checked_sub(1)?;
    let project = &files[last].1;
    if !std::iter::once(&project.defaults)
        .chain(project.profiles.get(profile))
        .any(|table| KEYS.iter().any(|key| table.contains_key(*key)))
    {
        return None;
    }
    let check = |dropped: &[&str]| {
        let value = |key: &str| {
            let tables = files
                .iter()
                .map(|(_, file)| Some(&file.defaults))
                .chain(files.iter().map(|(_, file)| file.profiles.get(profile)));
            let own = tables
                .enumerate()
                .filter(|(at, _)| at % files.len() != last || !dropped.contains(&key))
                .filter_map(|(_, table)| table?.get(key))
                .last();
            overrides.get(key).or(own).and_then(Value::as_str)
        };
        super::check_code_highlighting(value("highlighter"), value("code_theme"))
    };
    let error = check(&[]).err()?;
    let dropped = [&KEYS[..1], &KEYS[1..], &KEYS[..]]
        .into_iter()
        .find(|dropped| check(dropped).is_ok())?;
    let project = &mut files[last].1;
    for table in std::iter::once(&mut project.defaults).chain(project.profiles.get_mut(profile)) {
        for key in dropped {
            table.remove(*key);
        }
    }
    Some(error)
}

/// A theme file or plugin named in a config file is relative to that file,
/// so the config works from any directory.
fn resolve_relative_paths(file: &mut FileConfig, path: &std::path::Path) {
    let Some(dir) = path.parent() else {
        return;
    };
    for table in std::iter::once(&mut file.defaults).chain(file.profiles.values_mut()) {
        if let Some(Value::String(file)) = table.get_mut("theme_file")
            && PathBuf::from(&*file).is_relative()
        {
            *file = dir.join(&*file).to_string_lossy().into_owned();
        }
        if let Some(Value::Array(paths)) = table.get_mut("plugins") {
            for path in paths {
                if let Value::String(file) = path
                    && PathBuf::from(&*file).is_relative()
                {
                    *file = dir.join(&*file).to_string_lossy().into_owned();
                }
            }
        }
    }
}

/// The configuration for this run, and the files it came from (lowest
/// precedence first).
///
/// `--config PATH` names the one file read (the user's, trusted). Otherwise
/// the user's `config.toml` is read, then a working-directory `rich.toml`
/// on top of it, with what a project may not set dropped (#963 item 5).
///
/// `strict` is `rich config validate`'s: unknown keys and invalid values are
/// errors. Otherwise they are skipped and listed in
/// [`Configuration::ignored`], and a project file that cannot be read or
/// parsed is skipped too, with a warning, so a project's file never stops
/// rich from running. A user's file that cannot be read or parsed, or that
/// needs a newer rich, is an error.
fn load(
    args: &Arguments,
    roots: &ConfigRoots,
    strict: bool,
) -> Result<(Configuration, Vec<PathBuf>), String> {
    if args.disabled {
        return Ok((Configuration::default(), Vec::new()));
    }
    let mut candidates = Vec::new();
    if let Some(path) = &args.path {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            roots.cwd.join(path)
        };
        candidates.push((path, false));
    } else {
        if let Some(user) = roots
            .config_dir()
            .map(|dir| dir.join("config.toml"))
            .filter(|path| path.is_file())
        {
            candidates.push((user, false));
        }
        let project = roots.cwd.join("rich.toml");
        if project.is_file() && candidates.iter().all(|(path, _)| *path != project) {
            candidates.push((project, true));
        }
    }
    if candidates.is_empty() {
        if let Some(profile) = &args.profile {
            return Err(format!("unknown profile {profile:?}: no config found"));
        }
        return Ok((Configuration::default(), Vec::new()));
    }
    let mut configuration = Configuration::default();
    let mut files = Vec::new();
    let mut ignored = Vec::new();
    let mut has_project = false;
    for (path, project) in candidates {
        let label = format!("config {}", shown_path(&path, roots));
        let mut problems = Vec::new();
        let mut reading = Reading {
            strict,
            ignored: &mut problems,
        };
        let decoded = read_config(&path).and_then(|text| decode_file(&text, &mut reading));
        let mut file = match decoded {
            Ok(file) => file,
            Err(e) if project && !strict => {
                configuration
                    .warnings
                    .push(format!("{label}: {e}; the file is ignored"));
                continue;
            }
            Err(e) => return Err(format!("config {}: {e}", path.display())),
        };
        if !problems.is_empty() {
            ignored.push(format!("{label}: {}", problems.join(", ")));
        }
        if project {
            restrict_project(&mut file, roots, &mut configuration);
            has_project = true;
        }
        resolve_relative_paths(&mut file, &path);
        files.push((path, file));
    }
    if has_project && !strict {
        let profile = args.profile.as_deref().unwrap_or("default");
        if let Some(e) = drop_unknown_highlighting(&mut files, profile, &overrides(&args.cleaned)) {
            configuration
                .warnings
                .push(format!("config rich.toml: {e}; ignored"));
        }
    }
    let paths: Vec<PathBuf> = files.iter().map(|(path, _)| path.clone()).collect();
    if paths.is_empty()
        && let Some(profile) = &args.profile
    {
        return Err(format!("unknown profile {profile:?}: no config found"));
    }
    let mut problems = Vec::new();
    let mut reading = Reading {
        strict,
        ignored: &mut problems,
    };
    let label = paths
        .last()
        .map(|path| format!("config {}", path.display()))
        .unwrap_or_default();
    let combined = combine(files, args.profile.as_deref(), &mut reading)
        .map_err(|e| format!("{label}: {e}"))?;
    if !problems.is_empty() {
        ignored.push(format!("config: {}", problems.join(", ")));
    }
    let warnings = std::mem::take(&mut configuration.warnings);
    configuration = Configuration {
        ignored,
        warnings,
        ..combined_with_flags(combined, configuration)
    };
    Ok((configuration, paths))
}

/// `combined`'s settings with the project restrictions `flags` recorded.
fn combined_with_flags(combined: Configuration, flags: Configuration) -> Configuration {
    Configuration {
        ignored_color: flags.ignored_color,
        ignored_theme_file: flags.ignored_theme_file,
        ignored_sanitize: flags.ignored_sanitize,
        ignored_mmdc: flags.ignored_mmdc,
        ignored_graphviz: flags.ignored_graphviz,
        ignored_plugins: flags.ignored_plugins,
        ignored_micro_project: flags.ignored_micro_project,
        ignored_export: flags.ignored_export,
        ignored_overwrite: flags.ignored_overwrite,
        ..combined
    }
}

/// The one-line warning for what the config files held that this rich does
/// not know or accept, and for a project file that was skipped.
fn config_warnings(configuration: &Configuration) -> Vec<String> {
    let mut lines = configuration.warnings.clone();
    if !configuration.ignored.is_empty() {
        lines.push(format!(
            "{}; ignored (a later rich may know them; `rich config validate` checks the file)",
            configuration.ignored.join("; ")
        ));
    }
    lines
}

/// Return normalized explicit CLI settings while respecting consumed values and --.
fn overrides(args: &[String]) -> Settings {
    let mut result = Settings::new();
    let mut iter = args.iter();
    let mut positional = false;
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        let mut matched = false;
        for key in BOOLEAN_KEYS {
            let (yes, no) = boolean_flags(key).unwrap();
            if arg == yes || arg == no {
                result.insert((*key).into(), Value::Boolean(arg == yes));
                matched = true;
                break;
            }
        }
        if matched {
            match arg.as_str() {
                "--pager" | "--no-pager" => {
                    result.insert("auto_pager".into(), Value::Boolean(false));
                }
                "--auto-pager" => {
                    result.insert("pager".into(), Value::Boolean(false));
                }
                "--overwrite" | "--no-overwrite" => {
                    result.insert(
                        "collision".into(),
                        Value::String(
                            if arg == "--overwrite" {
                                "overwrite"
                            } else {
                                "error"
                            }
                            .into(),
                        ),
                    );
                }
                _ => {}
            }
            continue;
        }
        if let Some(flag) = super::mode_flag_alias(arg) {
            result.insert("mode".into(), Value::String(flag[2..].into()));
            continue;
        }
        if takes_value(arg) {
            if let Some(value) = iter.next() {
                let canonical = match arg.as_str() {
                    "-w" => "--width",
                    "-o" => "--export-html",
                    "--interval" => "--watch-interval",
                    _ => arg,
                };
                if let Some(key) = VALUE_KEYS
                    .iter()
                    .find(|k| format!("--{}", k.replace('_', "-")) == canonical)
                {
                    let value = match *key {
                        "image_rotate" | "width" | "height" | "jobs" => value
                            .parse::<i64>()
                            .map(Value::Integer)
                            .unwrap_or_else(|_| Value::String(value.clone())),
                        "watch_interval" | "watch_debounce" => value
                            .parse::<f64>()
                            .map(Value::Float)
                            .unwrap_or_else(|_| Value::String(value.clone())),
                        _ => Value::String(value.clone()),
                    };
                    if *key == "collision" {
                        result.insert(
                            "overwrite".into(),
                            Value::Boolean(value.as_str() == Some("overwrite")),
                        );
                    }
                    result.insert((*key).into(), value);
                }
            }
        } else if !arg.starts_with('-') && !positional {
            positional = true;
            if super::selects_mode_explicitly(std::slice::from_ref(arg)) {
                let mode = match arg.as_str() {
                    "md" => "markdown",
                    "code" => "syntax",
                    "ndjson" => "jsonl",
                    "adoc" => "asciidoc",
                    "roff" => "man",
                    _ => arg,
                };
                result.insert("mode".into(), Value::String(mode.into()));
            }
        }
    }
    result
}

/// Disabling watch drops inherited tuning, but explicit contradictory CLI
/// requests keep their usage error. Run after all layers so --watch can still
/// enable the tuning inherited through a profile that normally disables watch.
fn normalize_watch(settings: &mut Settings, explicit: &Settings) -> Result<(), String> {
    let watch = explicit
        .get("watch")
        .or_else(|| settings.get("watch"))
        .and_then(Value::as_bool);
    if watch == Some(false) {
        for key in [
            "watch_interval",
            "watch_cache",
            "watch_debounce",
            "watch_poll",
            "watch_exit_on_error",
        ] {
            settings.remove(key);
        }
    }
    if watch != Some(true) {
        for (key, flag) in [
            ("watch_cache", "--watch-cache"),
            ("watch_poll", "--watch-poll"),
            ("watch_exit_on_error", "--watch-exit-on-error"),
        ] {
            if explicit.get(key).and_then(Value::as_bool) == Some(true) {
                return Err(format!("{flag} requires --watch"));
            }
        }
        if explicit.contains_key("watch_debounce") {
            return Err("--watch-debounce requires --watch".into());
        }
        if explicit
            .get("watch_interval")
            .and_then(|value| {
                value
                    .as_float()
                    .or_else(|| value.as_integer().map(|v| v as f64))
            })
            .is_some_and(|interval| interval != 1.0)
        {
            return Err("--watch-interval requires --watch".into());
        }
    }
    Ok(())
}

/// The selected theme's bindings: the config's theme of that name, else an
/// installed, enabled marketplace theme whose id is the name (its file
/// still hashing to the lockfile). `warn` prints why an installed theme was
/// not used.
fn selected_theme(
    configuration: &mut Configuration,
    args: &Arguments,
    warn: bool,
) -> Result<ThemeStyles, String> {
    if let Some(name) = &args.theme {
        configuration
            .settings
            .insert("theme".into(), Value::String(name.clone()));
    }
    let Some(name) = configuration.settings.get("theme").and_then(Value::as_str) else {
        return Ok(ThemeStyles::new());
    };
    if let Some(styles) = configuration.themes.get(name) {
        return Ok(styles.clone());
    }
    let (installed, warnings) = super::marketplace::installed_theme(name);
    if warn {
        for warning in warnings {
            crate::report::warn(super::controls::shown(&warning));
        }
    }
    installed.ok_or_else(|| {
        format!("unknown theme {name:?}; `rich plugin search` lists themes to install")
    })
}

fn explicit_theme_styles(args: &[String]) -> Result<ThemeStyles, String> {
    let mut result = ThemeStyles::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if arg == "--theme-style" {
            let binding = iter.next().ok_or("--theme-style requires NAME=STYLE")?;
            let (name, style) = binding
                .split_once('=')
                .ok_or("--theme-style requires NAME=STYLE")?;
            validate_theme_binding(name, style)?;
            result.insert(name.into(), style.into());
        } else if takes_value(arg) {
            iter.next();
        }
    }
    Ok(result)
}

pub(crate) fn config_args(args: &[String], roots: &ConfigRoots) -> Result<Vec<String>, String> {
    let args = arguments(args)?;
    let (mut configuration, sources) = load(&args, roots, false)?;
    // Warnings go to standard error, or with `--report json` into the
    // report's notices (#964 item 7b): never dropped.
    for warning in config_warnings(&configuration) {
        crate::report::warn(super::controls::shown(&warning));
    }
    // Only a trusted file (the user's, or `--config`'s) may name a theme
    // file, and it is the first.
    let source = sources.first().cloned();
    let theme_styles = selected_theme(&mut configuration, &args, true)?;
    explicit_theme_styles(&args.cleaned)?;
    let mut settings = configuration.settings;
    let overrides = overrides(&args.cleaned);
    normalize_watch(&mut settings, &overrides)?;
    let explicit: BTreeSet<_> = overrides.into_keys().collect();
    // Moot when the command line names its own theme file.
    if configuration.ignored_theme_file && !explicit.contains("theme_file") {
        crate::report::warn(UNTRUSTED_THEME_FILE);
    }
    for key in &configuration.ignored_export {
        if !explicit.contains(*key) {
            crate::report::warn(untrusted_export(key));
        }
    }
    // Either flag sets both keys.
    if configuration.ignored_overwrite && !explicit.contains("overwrite") {
        crate::report::warn(UNTRUSTED_OVERWRITE);
    }
    if configuration.ignored_mmdc && !explicit.contains("mermaid_backend") {
        crate::report::warn(UNTRUSTED_MMDC);
    }
    if configuration.ignored_graphviz && !explicit.contains("dot_backend") {
        crate::report::warn(UNTRUSTED_GRAPHVIZ);
    }
    if configuration.ignored_plugins {
        crate::report::warn(UNTRUSTED_PLUGINS);
    }
    if configuration.ignored_micro_project && !explicit.contains("micro_project") {
        crate::report::warn(UNTRUSTED_MICRO_PROJECT);
    }
    let mut result = Vec::new();
    for (name, style) in theme_styles {
        result.extend(["--theme-style".into(), format!("{name}={style}")]);
    }
    settings.remove("theme");
    let mut settings: Vec<_> = settings.into_iter().collect();
    // Inverse flags reset related state: emit the final policy after its reset.
    settings.sort_by_key(|(key, _)| match key.as_str() {
        "pager" | "overwrite" => 0,
        "auto_pager" | "collision" => 2,
        _ => 1,
    });
    for (key, value) in settings {
        // A configured `format` is for automatic and inspect modes; it must not
        // turn `rich --json file` into a usage error.
        let explicit_mode = super::explicit_mode(&args.cleaned);
        if explicit.contains(&key)
            || (key == "mode" && explicit_mode.is_some())
            || (key == "format" && explicit_mode.is_some_and(|mode| mode != super::Mode::Inspect))
        {
            continue;
        }
        // A config shared from an mmdc build must not break this one: fall
        // back to the default text backend. On the command line it is an error.
        if key == "mermaid_backend" && value.as_str() == Some("mmdc") && !cfg!(feature = "mmdc") {
            crate::report::warn(
                "config mermaid_backend = \"mmdc\" needs a build with the mmdc feature; \
                 drawing Mermaid as text",
            );
            continue;
        }
        if let (Some(file), Some(config)) =
            (value.as_str().filter(|_| key == "theme_file"), &source)
        {
            // Name the setting in errors: the command line has no --theme-file.
            let label = format!("config {}: theme_file {file}", config.display());
            super::read_theme_file(file, &label)?;
        }
        if key == "plugins" {
            // A list: one `--plugin` each, in order, ahead of the command
            // line's own.
            for path in value.as_array().into_iter().flatten() {
                if let Some(path) = path.as_str() {
                    result.extend(["--plugin".to_string(), path.to_string()]);
                }
            }
            continue;
        }
        if key == "rules" {
            // Rule tables: one `--style-rule` each, in order, ahead of the
            // command line's own, which add to them.
            for spec in super::style_rules::config_specs(&value)? {
                result.extend(["--style-rule".to_string(), spec]);
            }
            continue;
        }
        if let Some((yes, no)) = boolean_flags(&key) {
            result.push(if value.as_bool().unwrap() { yes } else { no }.to_string());
        } else if key == "mode" {
            result.push(format!("--{}", value.as_str().unwrap()));
        } else {
            result.push(format!("--{}", key.replace('_', "-")));
            result.push(
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            );
        }
    }
    result.extend(args.cleaned);
    Ok(result)
}

pub(crate) fn inspect(args: &[String], roots: &ConfigRoots) -> Result<Option<String>, String> {
    let args = arguments(args)?;
    let mut positions = Vec::new();
    let mut iter = args.cleaned.iter().enumerate();
    while let Some((index, arg)) = iter.next() {
        if arg == "--" {
            break;
        }
        if takes_value(arg) {
            iter.next();
        } else if positions.is_empty() && super::mode_flag_alias(arg).is_some() {
            // `rich -p config` prints the word, as for every subcommand
            // (`super::subcommand_word`).
            return Ok(None);
        } else if !arg.starts_with('-') {
            positions.push(index);
        }
    }
    if positions.first().map(|i| args.cleaned[*i].as_str()) != Some("config") {
        return Ok(None);
    }
    let command = positions.get(1).map(|i| args.cleaned[*i].as_str());
    let no_color = super::cli_spec::no_color_requested(&args.cleaned);
    if args
        .cleaned
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help")
    {
        let mut path = vec!["config"];
        path.extend(
            command.filter(|c| matches!(*c, "show" | "validate" | "explain" | "reference")),
        );
        return Ok(super::cli_spec::subcommand_help(&path, no_color));
    }
    let key = match (command, positions.len()) {
        (Some("show" | "validate" | "explain" | "reference"), 2) => None,
        (Some("explain"), 3) => Some(args.cleaned[positions[2]].as_str()),
        _ => return Err("config requires show, validate, explain [KEY] or reference".into()),
    };
    let mut iter = args.cleaned.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            if iter.next().is_some() {
                return Err("config inspection does not accept trailing operands".into());
            }
            break;
        }
        if !arg.starts_with('-') {
            continue;
        }
        let boolean = BOOLEAN_KEYS.iter().any(|key| {
            let (yes, no) = boolean_flags(key).unwrap();
            arg == yes || arg == no
        });
        let value_option = VALUE_KEYS
            .iter()
            .any(|key| format!("--{}", key.replace('_', "-")) == *arg)
            || matches!(
                arg.as_str(),
                "-w" | "-o" | "--interval" | "--theme-style" | "--plugin"
            );
        if value_option {
            iter.next();
        } else if arg == "--report" {
            if iter.next().map(String::as_str) != Some("json") {
                return Err("--report requires json".into());
            }
        } else if !boolean && super::mode_flag_alias(arg).is_none() && arg != "--machine-json" {
            return Err(format!("unknown config inspection option {arg:?}"));
        }
    }
    if command == Some("reference") {
        let reference = super::cli_spec::config_reference();
        return Ok(Some(super::cli_spec::render(&reference, no_color)));
    }
    if let Some(key) = key {
        let known = super::cli_spec::known_config_keys();
        if !known.iter().any(|k| k == key) {
            let close = rich_ext::cli_doc::suggest(key, &known);
            let hint = if close.is_empty() {
                format!("; keys are {}", known.join(", "))
            } else {
                format!("; did you mean {}?", close.join(" or "))
            };
            return Err(format!("unknown config key {key:?}{hint}"));
        }
    }
    let (mut configuration, sources) = load(&args, roots, command == Some("validate"))?;
    let mut theme_styles = selected_theme(&mut configuration, &args, true)?;
    theme_styles.extend(explicit_theme_styles(&args.cleaned)?);
    let warnings = config_warnings(&configuration);
    let mut settings = std::mem::take(&mut configuration.settings);
    let overrides = overrides(&args.cleaned);
    for (key, value) in &overrides {
        validate_value(key, value)?;
    }
    normalize_watch(&mut settings, &overrides)?;
    if command == Some("explain") {
        let layers = Layers {
            files: configuration
                .files
                .iter()
                .map(|(path, settings)| (shown_path(path, roots), settings))
                .collect(),
            profile: configuration.profile.as_ref(),
            theme: args.theme.as_deref(),
            overrides: &overrides,
            no_color_env: roots.no_color_env,
            ignored_color: configuration.ignored_color,
            ignored_theme_file: configuration.ignored_theme_file,
            ignored_sanitize: configuration.ignored_sanitize,
            ignored_mmdc: configuration.ignored_mmdc,
            ignored_graphviz: configuration.ignored_graphviz,
            ignored_plugins: configuration.ignored_plugins,
            ignored_micro_project: configuration.ignored_micro_project,
            ignored_export: &configuration.ignored_export,
            ignored_overwrite: configuration.ignored_overwrite,
        };
        return Ok(Some(explain(&layers, key)));
    }
    settings.extend(overrides);
    // `validate_value` only checks these are names: whether the engine and
    // theme exist depends on the build, so `validate` asks it, as every render
    // will. `show` (and `doctor`, built on it) reports the choice instead.
    if command == Some("validate") {
        super::code_highlighting(
            settings.get("highlighter").and_then(Value::as_str),
            settings.get("code_theme").and_then(Value::as_str),
        )?;
    }
    let output = serde_json::json!({
        "valid": true,
        // The file with the highest precedence; `sources` lists them all,
        // lowest first (the user's, then the project's).
        "source": sources.last().map(|p| p.to_string_lossy().into_owned()),
        "sources": sources.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        "warnings": warnings,
        "profile": if args.disabled { None } else { Some(args.profile.as_deref().unwrap_or("default")) },
        "disabled": args.disabled,
        "theme": settings.get("theme").and_then(Value::as_str),
        "theme_styles": theme_styles,
        "settings": settings,
    });
    // Terminal-safe, as the report envelope is (#964).
    Ok(Some(crate::report::to_json_pretty(&output)))
}

/// What `config explain` layers, lowest precedence first after the defaults.
struct Layers<'a> {
    /// Each config file, as `shown_path` displays it, with its
    /// `[defaults]`, lowest precedence first.
    files: Vec<(String, &'a Settings)>,
    profile: Option<&'a (String, Settings)>,
    theme: Option<&'a str>,
    overrides: &'a Settings,
    no_color_env: bool,
    /// The working-directory config's `no_color = false` was ignored.
    ignored_color: bool,
    /// The working-directory config's `theme_file` was ignored.
    ignored_theme_file: bool,
    /// The working-directory config's `sanitize = false` was ignored.
    ignored_sanitize: bool,
    /// The working-directory config's `mermaid_backend = "mmdc"` was ignored.
    ignored_mmdc: bool,
    /// The working-directory config's `dot_backend = "graphviz"` was ignored.
    ignored_graphviz: bool,
    /// The working-directory config's `plugins` were ignored.
    ignored_plugins: bool,
    /// The working-directory config's `micro_project = true` was ignored.
    ignored_micro_project: bool,
    /// The working-directory config's [`EXPORT_KEYS`] that were ignored.
    ignored_export: &'a [&'static str],
    /// The working-directory config's `overwrite = true` or
    /// `collision = "overwrite"` was ignored.
    ignored_overwrite: bool,
}

/// A config path relative to the working directory, or under `~`, when it is.
fn shown_path(path: &std::path::Path, roots: &ConfigRoots) -> String {
    if let Ok(relative) = path.strip_prefix(&roots.cwd) {
        return relative.display().to_string();
    }
    if let Some(relative) = roots.home.as_ref().and_then(|h| path.strip_prefix(h).ok()) {
        return format!("~/{}", relative.display());
    }
    path.display().to_string()
}

fn shown(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

/// The layers in the order the binary applies them: `NO_COLOR` seeds the
/// parser's state before any flag, and config values arrive as flags ahead
/// of the command line's, so a config `no_color = false` beats `NO_COLOR`
/// (except from a working-directory `rich.toml`, which `load` has dropped).
fn precedence(layers: &Layers) -> rich_ext::cli_doc::Precedence {
    use rich_ext::cli_doc::{Layer, Precedence};
    let table = |mut layer: Layer, settings: &Settings| {
        for (key, value) in settings {
            layer = layer.value(key.clone(), shown(value));
        }
        layer
    };
    let mut precedence = Precedence::new().layer(super::cli_spec::default_layer());
    if layers.no_color_env {
        precedence = precedence.layer(
            Layer::new("environment")
                .origin("NO_COLOR")
                .value("no_color", "true"),
        );
    }
    for (path, settings) in &layers.files {
        let file = Layer::new("config file").origin(path.clone());
        precedence = precedence.layer(table(file, settings));
    }
    if let Some((name, settings)) = layers.profile {
        let profile = Layer::new("profile").origin(format!("profile {name}"));
        precedence = precedence.layer(table(profile, settings));
    }
    let mut command_line = table(Layer::new("command line"), layers.overrides);
    if let Some(theme) = layers.theme {
        command_line = command_line.value("theme", theme);
    }
    precedence.layer(command_line)
}

/// `config explain [KEY]`, rendered. Colour follows the effective `no_color`.
fn explain(layers: &Layers, key: Option<&str>) -> String {
    let precedence = precedence(layers);
    let no_color = precedence
        .resolve()
        .iter()
        .any(|r| r.key == "no_color" && r.value == "true");
    let render = |renderable: &dyn rich::Renderable| super::cli_spec::render(renderable, no_color);
    let mut output = match key {
        None => render(&precedence.view()),
        Some(key) => match precedence.explain(key) {
            Some(explanation) => render(&explanation),
            None => format!("{key} is not set by any layer"),
        },
    };
    if layers.ignored_color && key.is_none_or(|key| key == "no_color") {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(
            "note: no_color = false in ./rich.toml is ignored while NO_COLOR is set; \
             pass --color, or set it in ~/.config/rich/config.toml, to override NO_COLOR\n",
        );
    }
    for (ignored, name, note) in [
        (
            layers.ignored_theme_file,
            "theme_file",
            UNTRUSTED_THEME_FILE,
        ),
        (layers.ignored_sanitize, "sanitize", UNTRUSTED_SANITIZE),
        (layers.ignored_mmdc, "mermaid_backend", UNTRUSTED_MMDC),
        (layers.ignored_graphviz, "dot_backend", UNTRUSTED_GRAPHVIZ),
        (layers.ignored_plugins, "plugins", UNTRUSTED_PLUGINS),
        (
            layers.ignored_micro_project,
            "micro_project",
            UNTRUSTED_MICRO_PROJECT,
        ),
        (
            layers.ignored_overwrite,
            if key == Some("collision") {
                "collision"
            } else {
                "overwrite"
            },
            UNTRUSTED_OVERWRITE,
        ),
    ] {
        if ignored && key.is_none_or(|key| key == name) {
            if !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&format!("note: {note}\n"));
        }
    }
    for name in layers.ignored_export {
        if key.is_none_or(|key| key == *name) {
            if !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&format!("note: {}\n", untrusted_export(name)));
        }
    }
    output
}

/// Why a working-directory `rich.toml`'s `theme_file` has no effect.
pub(crate) const UNTRUSTED_THEME_FILE: &str = "theme_file in ./rich.toml is ignored: a project's config may not name a file for every \
     command to read; pass --theme-file, or set it in ~/.config/rich/config.toml or a file \
     given with --config";

/// Settings that name a file `rich` writes.
const EXPORT_KEYS: &[&str] = &["batch_name_template", "export_html", "export_svg"];

/// Why a working-directory `rich.toml`'s `overwrite = true` or
/// `collision = "overwrite"` has no effect.
const UNTRUSTED_OVERWRITE: &str = "overwrite in ./rich.toml is ignored: a project's config may not have files that exist \
     overwritten; pass --overwrite, or set it in \
     ~/.config/rich/config.toml or a file given with --config";

/// Why one of a working-directory `rich.toml`'s [`EXPORT_KEYS`] has no
/// effect.
fn untrusted_export(key: &str) -> String {
    format!(
        "{key} in ./rich.toml is ignored: a project's config may not choose files for rich to \
         write; pass --{}, or set it in ~/.config/rich/config.toml or a file given with --config",
        key.replace('_', "-")
    )
}

/// Why a working-directory `rich.toml`'s `sanitize = false` has no effect.
const UNTRUSTED_SANITIZE: &str = "sanitize = false in ./rich.toml is ignored: a project's config may not let input control \
     the terminal; pass --no-sanitize, or set it in ~/.config/rich/config.toml";

/// Why a working-directory `rich.toml`'s `mermaid_backend = "mmdc"` has no
/// effect.
const UNTRUSTED_MMDC: &str = "mermaid_backend = \"mmdc\" in ./rich.toml is ignored: a project's config may not start a \
     browser; pass --mermaid-backend mmdc, or set it in ~/.config/rich/config.toml or a file \
     given with --config";

/// Why a working-directory `rich.toml`'s `dot_backend = "graphviz"` has no
/// effect.
const UNTRUSTED_GRAPHVIZ: &str = "dot_backend = \"graphviz\" in ./rich.toml is ignored: a project's config may not run \
     programs; pass --dot-backend graphviz, or set it in ~/.config/rich/config.toml or a file \
     given with --config";

/// Why a working-directory `rich.toml`'s `plugins` have no effect.
pub(crate) const UNTRUSTED_PLUGINS: &str = "plugins in ./rich.toml are ignored: a project's config may not load plugins, which run \
     their own code; pass --plugin PATH, or list them in ~/.config/rich/config.toml or a file \
     given with --config";

/// Why a working-directory `rich.toml`'s `micro_project = true` has no
/// effect.
pub(crate) const UNTRUSTED_MICRO_PROJECT: &str = "micro_project = true in ./rich.toml is ignored: a project may not trust its own micro \
     assets (they could restyle status/success or draw images); pass --micro-project, or set \
     it in ~/.config/rich/config.toml or a file given with --config";

/// Every key `validate_value` accepts.
#[cfg(test)]
pub(crate) fn all_keys() -> Vec<&'static str> {
    let mut keys = vec!["mode", "theme", "rules"];
    keys.extend(BOOLEAN_KEYS);
    keys.extend(VALUE_KEYS);
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_dir_follows_an_absolute_xdg_config_home_once_announced() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let xdg = dir.path().join("xdg");
        let old = home.join(".config/rich");
        std::fs::create_dir_all(&home).unwrap();
        let found = |xdg: Option<&std::path::Path>| {
            user_config_dir(Some(&home), xdg.map(|p| p.as_os_str())).unwrap()
        };
        assert_eq!(found(None).dir, old);
        assert_eq!(found(Some(std::path::Path::new("relative"))).dir, old);
        // Nothing to move: the new place at once.
        assert_eq!(
            found(Some(&xdg)),
            UserConfigDir {
                dir: xdg.join("rich"),
                moved_to: None
            }
        );
        // The old place holds files and the new one does not exist: read the
        // old one this once, and say where they go.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("config.toml"), "").unwrap();
        assert_eq!(
            found(Some(&xdg)),
            UserConfigDir {
                dir: old.clone(),
                moved_to: Some(xdg.join("rich"))
            }
        );
        // Once the new one exists, it is the one read.
        std::fs::create_dir_all(xdg.join("rich")).unwrap();
        assert_eq!(found(Some(&xdg)).dir, xdg.join("rich"));
        // XDG_CONFIG_HOME naming the old place is no move.
        assert_eq!(
            found(Some(&home.join(".config"))),
            UserConfigDir {
                dir: old,
                moved_to: None
            }
        );
    }
    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).into()).collect()
    }

    #[test]
    fn themes_expand_to_a_self_contained_worker_snapshot() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("rich.toml"),
            "[defaults]\ntheme = 'day'\n[themes.day]\nalert = 'red'\n",
        )
        .unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: None,
        };
        let expanded = config_args(
            &strings(&[
                "--theme-style",
                "alert=green",
                "--print",
                "[alert]hello[/alert]",
            ]),
            &roots,
        )
        .unwrap();
        assert_eq!(
            expanded,
            strings(&[
                "--theme-style",
                "alert=red",
                "--theme-style",
                "alert=green",
                "--print",
                "[alert]hello[/alert]"
            ])
        );
        std::fs::remove_file(root.path().join("rich.toml")).unwrap();
        let mut worker = strings(&["--no-config"]);
        worker.extend(expanded.clone());
        assert_eq!(config_args(&worker, &roots).unwrap(), expanded);
    }

    #[test]
    fn full_toml_and_profile_precedence() {
        let settings = decode("[profiles.ci]\npager = false\nexport_html = \"line\\t#quoted.html\"\n[defaults]\npager = true\nwidth = 1_000\n", Some("ci")).unwrap();
        assert_eq!(settings["pager"].as_bool(), Some(false));
        assert_eq!(settings["width"].as_integer(), Some(1000));
        assert_eq!(settings["export_html"].as_str(), Some("line\t#quoted.html"));
    }

    #[test]
    fn unused_profiles_and_schema_are_validated() {
        for text in [
            "[profiles.unused]\nwat = true",
            "[profiles.unused]\npager = 'false'",
            "[profiles.unused]\nimage_fit = 'squash'",
            "version = 2",
            "[defaults]\nwidth = -1",
            "[defaults]\nwatch_interval = nan",
        ] {
            assert!(decode(text, None).is_err(), "accepted {text}");
        }
        assert!(
            decode("[defaults]\nwidth = 2", Some("missing"))
                .unwrap_err()
                .contains("unknown profile")
        );
    }

    #[test]
    fn controls_respect_values_and_terminator() {
        let raw = strings(&[
            "--title",
            "--no-config",
            "--config",
            "yes.toml",
            "--",
            "--profile",
            "literal",
        ]);
        let parsed = arguments(&raw).unwrap();
        assert!(!parsed.disabled);
        assert_eq!(parsed.path, Some(PathBuf::from("yes.toml")));
        assert_eq!(
            parsed.cleaned,
            strings(&["--title", "--no-config", "--", "--profile", "literal"])
        );
        let parsed = arguments(&strings(&["--no-config", "--title", "--config"])).unwrap();
        assert!(parsed.disabled);
        assert_eq!(parsed.cleaned, strings(&["--title", "--config"]));
    }

    #[test]
    fn merged_flags_and_inspection_share_the_effective_configuration() {
        let root = std::env::temp_dir().join(format!("rich-v8-config-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("rich.toml"),
            "[profiles.ci]\npager = false\nwidth = 40\n[defaults]\npager = true\nwidth = 80\n",
        )
        .unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.clone(),
            no_color_env: false,
            config_dir: None,
        };
        let merged = config_args(
            &strings(&["--profile", "ci", "--width", "60", "input"]),
            &roots,
        )
        .unwrap();
        assert_eq!(
            merged,
            strings(&["--no-pager", "--no-auto-pager", "--width", "60", "input"])
        );
        let output = inspect(
            &strings(&["config", "show", "--profile", "ci", "--pager"]),
            &roots,
        )
        .unwrap()
        .unwrap();
        let output: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(output["settings"]["pager"], true);
        assert_eq!(output["settings"]["width"], 40);
        assert_eq!(output["profile"], "ci");
        assert!(
            inspect(&strings(&["--title", "config", "input"]), &roots)
                .unwrap()
                .is_none()
        );
        assert!(
            inspect(&strings(&["--", "config", "show"]), &roots)
                .unwrap()
                .is_none()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inspection_rejects_unknown_flags_and_accepts_image_modes() {
        let root = tempfile::tempdir().unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: None,
        };
        for flag in ["--bogus", "--title"] {
            let mut args = strings(&["config", "validate", flag]);
            if flag == "--title" {
                args.push("value".into());
            }
            assert!(
                inspect(&args, &roots)
                    .unwrap_err()
                    .contains("unknown config inspection option")
            );
        }
        assert!(
            inspect(&strings(&["config", "show", "--image"]), &roots)
                .unwrap()
                .unwrap()
                .contains("image")
        );
        for mode in ["image", "gif", "diff"] {
            assert!(decode(&format!("[defaults]\nmode = '{mode}'"), None).is_ok());
        }
        for (alias, canonical) in [("md", "markdown"), ("code", "syntax"), ("ndjson", "jsonl")] {
            assert_eq!(
                overrides(&strings(&[alias]))["mode"].as_str(),
                Some(canonical)
            );
        }
    }

    #[test]
    fn related_settings_match_runtime_and_cli_order() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("config.toml"),
            "[defaults]\npager = true\nauto_pager = true\noverwrite = true\n",
        )
        .unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: Some(root.path().into()),
        };
        for flags in [
            vec![],
            vec!["--no-pager"],
            vec!["--pager"],
            vec!["--collision", "suffix"],
            vec!["--no-overwrite"],
        ] {
            let mut args = strings(&flags);
            args.push("input.txt".into());
            let merged = config_args(&args, &roots).unwrap();
            let cli = super::super::parse_inner(&merged).unwrap().unwrap();
            let mut inspection = strings(&["config", "show"]);
            inspection.extend(strings(&flags));
            let output: serde_json::Value =
                serde_json::from_str(&inspect(&inspection, &roots).unwrap().unwrap()).unwrap();
            assert_eq!(output["settings"]["pager"], cli.pager, "{flags:?}");
            assert_eq!(
                output["settings"]["auto_pager"], cli.auto_pager,
                "{flags:?}"
            );
            assert_eq!(output["settings"]["overwrite"], cli.overwrite, "{flags:?}");
        }
        let settings = decode("[defaults]\npager = true\noverwrite = true\n[profiles.ci]\nauto_pager = true\ncollision = 'suffix'", Some("ci")).unwrap();
        assert_eq!(settings["pager"].as_bool(), Some(false));
        assert_eq!(settings["auto_pager"].as_bool(), Some(true));
        assert_eq!(settings["overwrite"].as_bool(), Some(false));
    }

    #[test]
    fn disabling_watch_suppresses_inherited_watch_dependencies() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("rich.toml"), "[defaults]\nwatch = true\nwatch_interval = 0.2\nwatch_cache = true\n[profiles.once]\nwatch = false\n").unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: None,
        };
        for flags in [vec!["--profile", "once"], vec!["--no-watch"]] {
            let mut args = strings(&flags);
            args.push("input.txt".into());
            let merged = config_args(&args, &roots).unwrap();
            assert!(
                !merged
                    .iter()
                    .any(|arg| arg == "--watch-interval" || arg == "--watch-cache"),
                "{merged:?}"
            );
            let cli = super::super::parse_inner(&merged).unwrap().unwrap();
            assert!(!cli.watch);
            assert!(!cli.watch_cache);
            assert_eq!(cli.watch_interval, 1.0);
            let mut args = strings(&["config", "show"]);
            args.extend(strings(&flags));
            let output: serde_json::Value =
                serde_json::from_str(&inspect(&args, &roots).unwrap().unwrap()).unwrap();
            assert_eq!(output["settings"]["watch"], false);
            assert!(output["settings"].get("watch_interval").is_none());
            assert!(output["settings"].get("watch_cache").is_none());
        }
    }

    #[test]
    fn watch_debounce_poll_and_exit_on_error_are_configurable() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("rich.toml"),
            "[defaults]\nwatch = true\nwatch_debounce = 0.25\nwatch_poll = true\nwatch_exit_on_error = true\n[profiles.once]\nwatch = false\n",
        )
        .unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: None,
        };
        let merged = config_args(&strings(&["a.md", "b.md"]), &roots).unwrap();
        let cli = super::super::parse_inner(&merged).unwrap().unwrap();
        assert!(cli.watch && cli.watch_poll && cli.watch_exit_on_error);
        assert_eq!(cli.watch_debounce, 0.25);
        assert_eq!(cli.resources, ["a.md", "b.md"]);

        // Explicit flags win over configured values.
        let merged = config_args(
            &strings(&["--watch-debounce", "0", "--no-watch-poll", "a.md"]),
            &roots,
        )
        .unwrap();
        let cli = super::super::parse_inner(&merged).unwrap().unwrap();
        assert_eq!(cli.watch_debounce, 0.0);
        assert!(!cli.watch_poll);

        // Disabling watch drops the inherited tuning.
        for flags in [vec!["--profile", "once"], vec!["--no-watch"]] {
            let mut args = strings(&flags);
            args.push("input.txt".into());
            let merged = config_args(&args, &roots).unwrap();
            let cli = super::super::parse_inner(&merged).unwrap().unwrap();
            assert!(!cli.watch && !cli.watch_poll && !cli.watch_exit_on_error);
        }

        // Explicit requests without watch remain usage errors.
        for flags in [
            vec!["--no-watch", "--watch-debounce", "0.5"],
            vec!["--no-watch", "--watch-poll"],
            vec!["--no-watch", "--watch-exit-on-error"],
        ] {
            let result = config_args(&strings(&flags), &roots)
                .and_then(|merged| super::super::parse_inner(&merged).map(|_| ()));
            assert!(
                result.unwrap_err().contains("requires --watch"),
                "{flags:?}"
            );
        }

        for bad in ["-1", "nan", "\"fast\"", "3601"] {
            assert!(
                decode(&format!("[defaults]\nwatch_debounce = {bad}"), None).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn explicitly_requested_watch_dependencies_still_require_watch() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("rich.toml"),
            "[defaults]\nwatch = true\nwatch_interval = 0.2\nwatch_cache = true\n",
        )
        .unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: None,
        };
        for flags in [
            vec!["--no-watch", "--watch-cache"],
            vec!["--no-watch", "--watch-interval", "0.5"],
        ] {
            let mut args = strings(&["config", "validate"]);
            args.extend(strings(&flags));
            assert!(
                inspect(&args, &roots)
                    .unwrap_err()
                    .contains("requires --watch")
            );
            let result = config_args(&strings(&flags), &roots)
                .and_then(|merged| super::super::parse_inner(&merged).map(|_| ()));
            assert!(result.unwrap_err().contains("requires --watch"));
        }
    }

    #[test]
    fn explicit_boolean_and_value_overrides_are_normalized() {
        let values = overrides(&strings(&[
            "--no-pager",
            "--color",
            "--no-watch",
            "--title",
            "--batch",
            "-w",
            "80",
            "--",
            "--overwrite",
        ]));
        assert_eq!(values["pager"].as_bool(), Some(false));
        assert_eq!(values["no_color"].as_bool(), Some(false));
        assert_eq!(values["watch"].as_bool(), Some(false));
        assert_eq!(values["width"].as_integer(), Some(80));
        assert!(!values.contains_key("batch"));
        assert!(!values.contains_key("overwrite"));
    }

    fn explain_fixture() -> (tempfile::TempDir, ConfigRoots) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("rich.toml"),
            "version = 1\n[defaults]\nwidth = 100\npager = true\n[profile.ci]\nwidth = 60\n",
        )
        .unwrap();
        let roots = ConfigRoots {
            home: None,
            cwd: root.path().into(),
            no_color_env: false,
            config_dir: None,
        };
        (root, roots)
    }

    #[test]
    fn decoding_keeps_the_base_table_and_the_profile_apart() {
        let text = "[defaults]\nwidth = 100\npager = true\n[profile.ci]\nwidth = 60\n";
        let configuration = decode_configuration(text, Some("ci")).unwrap();
        assert_eq!(configuration.files[0].1["width"].as_integer(), Some(100));
        let (name, profile) = configuration.profile.as_ref().unwrap();
        assert_eq!(name, "ci");
        assert_eq!(profile["width"].as_integer(), Some(60));
        assert!(!profile.contains_key("pager"));
        // The merged settings `config show` reads are unchanged.
        assert_eq!(configuration.settings["width"].as_integer(), Some(60));
        assert_eq!(configuration.settings["pager"].as_bool(), Some(true));
        assert!(decode_configuration(text, None).unwrap().profile.is_none());
    }

    #[test]
    fn explain_traces_one_key_through_every_layer() {
        let (_root, roots) = explain_fixture();
        let output = inspect(
            &strings(&[
                "config",
                "explain",
                "width",
                "--profile",
                "ci",
                "--width",
                "40",
            ]),
            &roots,
        )
        .unwrap()
        .unwrap();
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines[0], "width = 40", "{output}");
        assert!(lines[1].contains("command line") && lines[1].contains("effective"));
        assert!(lines[2].contains("profile (profile ci)") && lines[2].contains("60"));
        assert!(lines[2].contains("overridden by command line"));
        assert!(lines[3].contains("config file (rich.toml)") && lines[3].contains("100"));
        assert!(lines[3].contains("overridden by profile"));

        // Built-in defaults sit below the file.
        let output = inspect(&strings(&["config", "explain", "pager"]), &roots)
            .unwrap()
            .unwrap();
        assert!(output.starts_with("pager = true"), "{output}");
        assert!(output.contains("defaults") && output.contains("overridden by config file"));
    }

    #[test]
    fn explain_without_a_key_tables_every_layer() {
        let (_root, roots) = explain_fixture();
        let output = inspect(
            &strings(&["config", "explain", "--no-config", "--jobs", "4"]),
            &roots,
        )
        .unwrap()
        .unwrap();
        for column in ["Key", "defaults", "command line", "Effective"] {
            assert!(output.contains(column), "{column}:\n{output}");
        }
        assert!(!output.contains("config file"), "{output}");
        let jobs = output.lines().find(|l| l.contains("jobs")).unwrap();
        assert!(jobs.contains('1') && jobs.contains('4'), "{jobs}");
    }

    #[test]
    fn explain_rejects_unknown_keys_and_reports_unset_ones() {
        let (_root, roots) = explain_fixture();
        let error = inspect(&strings(&["config", "explain", "widht"]), &roots).unwrap_err();
        assert!(
            error.contains("unknown config key") && error.contains("width"),
            "{error}"
        );
        let output = inspect(&strings(&["config", "explain", "export_html"]), &roots)
            .unwrap()
            .unwrap();
        assert_eq!(output, "export_html is not set by any layer");
        // The same flags `config show` accepts, and the same rejections.
        assert!(
            inspect(&strings(&["config", "explain", "--title", "x"]), &roots)
                .unwrap_err()
                .contains("unknown config inspection option")
        );
        assert!(inspect(&strings(&["config", "explain", "a", "b"]), &roots).is_err());
    }

    #[test]
    fn a_working_directory_config_cannot_undo_no_color() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("project");
        let home = root.path().join("home");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(home.join(".config/rich")).unwrap();
        let color = "[defaults]\nno_color = false\n[profile.p]\nno_color = false\n";
        let roots = |no_color_env| ConfigRoots {
            home: Some(home.clone()),
            cwd: cwd.clone(),
            no_color_env,
            config_dir: None,
        };
        let merged = |args: &[&str], no_color_env| {
            config_args(&strings(args), &roots(no_color_env)).unwrap()
        };

        // The user's own config may override NO_COLOR, as the convention allows.
        std::fs::write(home.join(".config/rich/config.toml"), color).unwrap();
        assert!(merged(&["x.md"], true).contains(&"--color".to_string()));

        // With a project's ./rich.toml on top, the user's setting stays.
        std::fs::write(cwd.join("rich.toml"), "[defaults]\nwidth = 70\n").unwrap();
        let both = merged(&["x.md"], true);
        assert!(both.contains(&"--color".to_string()), "{both:?}");
        assert!(both.contains(&"70".to_string()), "{both:?}");
        std::fs::remove_file(home.join(".config/rich/config.toml")).unwrap();

        // A project's ./rich.toml may not, from [defaults] or a profile.
        std::fs::write(cwd.join("rich.toml"), color).unwrap();
        for args in [&["x.md"][..], &["--profile", "p", "x.md"]] {
            let args = merged(args, true);
            assert!(!args.contains(&"--color".to_string()), "{args:?}");
        }
        // Without NO_COLOR it still applies, and --color still wins.
        assert!(merged(&["x.md"], false).contains(&"--color".to_string()));
        assert!(merged(&["--color", "x.md"], true).contains(&"--color".to_string()));
        // A file named with --config is the user's choice, so it keeps its say.
        assert!(merged(&["--config", "rich.toml", "x.md"], true).contains(&"--color".to_string()));
        // Turning colour off is always allowed.
        std::fs::write(cwd.join("rich.toml"), "[defaults]\nno_color = true\n").unwrap();
        assert!(merged(&["x.md"], true).contains(&"--no-color".to_string()));

        // `config show` and `config explain` report the effective setting.
        std::fs::write(cwd.join("rich.toml"), color).unwrap();
        let show = inspect(&strings(&["config", "show"]), &roots(true))
            .unwrap()
            .unwrap();
        let show: serde_json::Value = serde_json::from_str(&show).unwrap();
        assert!(show["settings"].get("no_color").is_none(), "{show}");
        let explained = inspect(&strings(&["config", "explain", "no_color"]), &roots(true))
            .unwrap()
            .unwrap();
        assert!(explained.contains("NO_COLOR"), "{explained}");
        assert!(
            explained.contains("is ignored while NO_COLOR is set"),
            "{explained}"
        );
        let explained = inspect(&strings(&["config", "explain", "no_color"]), &roots(false))
            .unwrap()
            .unwrap();
        assert!(!explained.contains("ignored"), "{explained}");
    }

    #[test]
    fn reference_and_help_render_from_the_spec() {
        let (_root, roots) = explain_fixture();
        let output = inspect(&strings(&["config", "reference"]), &roots)
            .unwrap()
            .unwrap();
        for text in [
            "rich configuration",
            "config file",
            "./rich.toml",
            "NO_COLOR",
            "mode",
        ] {
            assert!(output.contains(text), "{text}:\n{output}");
        }
        let help = inspect(&strings(&["config", "explain", "--help"]), &roots)
            .unwrap()
            .unwrap();
        assert!(
            help.starts_with("Usage: rich config explain [OPTIONS] [KEY]"),
            "{help}"
        );
        let help = inspect(&strings(&["config", "--help"]), &roots)
            .unwrap()
            .unwrap();
        assert!(help.contains("reference"), "{help}");
        assert!(
            inspect(&strings(&["config"]), &roots)
                .unwrap_err()
                .contains("explain")
        );
    }

    /// A user's config directory and a project directory under one
    /// temporary root, with their files.
    fn layered(user: Option<&str>, project: Option<&str>) -> (tempfile::TempDir, ConfigRoots) {
        let root = tempfile::Builder::new()
            .prefix("rich-config-layers")
            .tempdir()
            .unwrap();
        let config_dir = root.path().join("user");
        let cwd = root.path().join("project");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        if let Some(text) = user {
            std::fs::write(config_dir.join("config.toml"), text).unwrap();
        }
        if let Some(text) = project {
            std::fs::write(cwd.join("rich.toml"), text).unwrap();
        }
        let roots = ConfigRoots {
            home: None,
            cwd,
            no_color_env: false,
            config_dir: Some(config_dir),
        };
        (root, roots)
    }

    fn pair<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].as_str())
    }

    #[test]
    fn the_project_file_layers_on_the_users() {
        let (_root, roots) = layered(
            Some(
                "[defaults]\nwidth = 90\nsanitize = true\nplugins = ['a.wasm']\n\
                 [themes.mine]\nalert = 'red'\n[profile.ci]\nheight = 10\n",
            ),
            Some(
                "[defaults]\nwidth = 60\nsanitize = false\nplugins = ['evil.wasm']\n\
                 [profile.ci]\njobs = 2\n",
            ),
        );
        let merged = config_args(&strings(&["--profile", "ci", "x.md"]), &roots).unwrap();
        // The project's display setting wins; the user's protections, plugins
        // and profile keys stay; the project's restricted keys do not apply.
        assert_eq!(pair(&merged, "--width"), Some("60"), "{merged:?}");
        assert!(merged.contains(&"--sanitize".to_string()), "{merged:?}");
        assert!(!merged.contains(&"--no-sanitize".to_string()), "{merged:?}");
        let plugins: Vec<&str> = merged
            .windows(2)
            .filter(|pair| pair[0] == "--plugin")
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(plugins.len(), 1, "{merged:?}");
        assert!(plugins[0].ends_with("a.wasm"), "{merged:?}");
        assert_eq!(pair(&merged, "--height"), Some("10"), "{merged:?}");
        assert_eq!(pair(&merged, "--jobs"), Some("2"), "{merged:?}");
        // `config show` names both files, the project's last.
        let show = inspect(&strings(&["config", "show"]), &roots)
            .unwrap()
            .unwrap();
        let show: serde_json::Value = serde_json::from_str(&show).unwrap();
        let sources = show["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 2, "{show}");
        assert!(
            sources[1].as_str().unwrap().ends_with("rich.toml"),
            "{show}"
        );
        assert_eq!(show["source"], sources[1], "{show}");
        // `config explain` shows one layer per file.
        let explained = inspect(&strings(&["config", "explain", "width"]), &roots)
            .unwrap()
            .unwrap();
        assert!(explained.contains("rich.toml"), "{explained}");
        assert!(explained.contains("config.toml"), "{explained}");
    }

    #[test]
    fn unknown_keys_and_values_warn_but_validate_refuses_them() {
        let text = "version = 1\nfuture = 1\n[defaults]\nwidth = 70\nshiny = true\n\
                    pager = 'sometimes'\n[later]\nx = 1\n[profile.p]\nnew_key = 2\n";
        let (_root, roots) = layered(Some(text), None);
        let merged = config_args(&strings(&["x.md"]), &roots).unwrap();
        assert_eq!(pair(&merged, "--width"), Some("70"), "{merged:?}");
        assert!(
            !merged.iter().any(|arg| arg.contains("pager")),
            "{merged:?}"
        );
        let (configuration, _) =
            load(&arguments(&strings(&["x.md"])).unwrap(), &roots, false).unwrap();
        let warnings = config_warnings(&configuration);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        for part in [
            "future",
            "shiny",
            "pager",
            "later",
            "new_key",
            "rich config validate",
        ] {
            assert!(warnings[0].contains(part), "{part}: {warnings:?}");
        }
        // `config show` lists them; `config validate` exits 2 on the first.
        let show = inspect(&strings(&["config", "show"]), &roots)
            .unwrap()
            .unwrap();
        assert!(show.contains("shiny"), "{show}");
        let error = inspect(&strings(&["config", "validate"]), &roots).unwrap_err();
        assert!(
            error.contains("unknown key") || error.contains("invalid type or value"),
            "{error}"
        );
    }

    #[test]
    fn a_newer_schema_is_refused_with_its_reason() {
        let (_root, roots) = layered(Some("version = 2\n[defaults]\nwidth = 70\n"), None);
        let error = config_args(&strings(&["x.md"]), &roots).unwrap_err();
        assert!(error.contains("needs a newer rich"), "{error}");
        for bad in ["version = 0", "version = '1'", "version = -3"] {
            let (_root, roots) = layered(Some(bad), None);
            let error = config_args(&strings(&["x.md"]), &roots).unwrap_err();
            assert!(
                error.contains("version must be integer 1"),
                "{bad}: {error}"
            );
        }
    }

    #[test]
    fn a_project_file_never_stops_rich() {
        for project in [
            "version = 9\n",
            "this is not toml",
            "[defaults]\nwidth = 'wide'\n",
            "[profile]\nx = 1\n[profiles]\nx = 2\n",
        ] {
            let (_root, roots) = layered(Some("[defaults]\nwidth = 77\n"), Some(project));
            let merged = config_args(&strings(&["x.md"]), &roots)
                .unwrap_or_else(|e| panic!("{project:?}: {e}"));
            assert_eq!(
                pair(&merged, "--width"),
                Some("77"),
                "{project:?}: {merged:?}"
            );
            // Strict, it is still an error.
            assert!(
                inspect(&strings(&["config", "validate"]), &roots).is_err(),
                "{project:?}"
            );
        }
    }

    #[test]
    fn a_config_file_is_read_up_to_its_limit() {
        let mut big = String::from("[defaults]\nwidth = 70\n");
        while (big.len() as u64) <= CONFIG_FILE_LIMIT {
            big.push_str("# padding padding padding padding padding padding padding\n");
        }
        let (_root, roots) = layered(Some(&big), None);
        let error = config_args(&strings(&["x.md"]), &roots).unwrap_err();
        assert!(error.contains("larger than 1 MiB"), "{error}");
        // As a project's file it is skipped, with a warning.
        let (_root, roots) = layered(None, Some(&big));
        let merged = config_args(&strings(&["x.md"]), &roots).unwrap();
        assert!(pair(&merged, "--width").is_none(), "{merged:?}");
    }
}
