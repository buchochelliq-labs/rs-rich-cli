//! `rich plugin`: find, install, update and check packages from the plugin
//! marketplace, on rs-rich-marketplace ([docs/design/marketplace.md](https://buchochelliq-labs.github.io/rs-rich-cli/design/marketplace/)).
//!
//! A binary-boundary convenience ([docs/PORTING.md](https://buchochelliq-labs.github.io/rs-rich-cli/PORTING/)): the crate verifies,
//! resolves and installs; this module prompts, prints and decides. Nothing
//! here changes how a render behaves, apart from what is installed and
//! enabled being used, each after its file is checked against the lockfile:
//! a WASM plugin loads on every run without `--plugin`
//! ([`installed_plugins`]), a micro pack loads into micro's user layer
//! ([`installed_micro_packs`]), and `--theme NAME` falls back to a theme
//! ([`installed_theme`]).
//!
//! - **The install directory** is `--plugin-dir DIR`, else `RICH_PLUGIN_DIR`,
//!   else `$XDG_DATA_HOME/rich/plugins` (`~/.local/share/rich/plugins`;
//!   `%LOCALAPPDATA%\rich\plugins` on Windows). The crate's lockfile
//!   (`marketplace.lock.json`) is there, and this module's own state
//!   (`marketplace.state.json`): the disabled packages, the last index
//!   accepted under each trust root, whatever location served it (to refuse
//!   a rollback), the key generations verified from each trust root (re-verified from that root whenever
//!   they are read, so the file cannot add a key), and the yank reasons last
//!   seen for what is installed. On Unix the directory is created private
//!   (mode 700).
//! - **The marketplace** is `--marketplace LOCATION`, else
//!   `RICH_MARKETPLACE`, else [`DEFAULT_MARKETPLACE`]: an `https://` base
//!   URL, or a local directory (a path or `file://` URL) laid out as the
//!   marketplace repository is. A local marketplace serves artifacts from
//!   its `artifacts/HOST/PATH` mirror only, never from the network, which
//!   is how the tests and the CI compatibility job run offline.
//! - **The trust root** is `--marketplace-keys FILE` (a `keys-N.json`), else
//!   `RICH_MARKETPLACE_KEYS`, else the keys compiled into
//!   rs-rich-marketplace. A root that is not the official one is said on
//!   every run (a `rich: note:` line, or the JSON report's `notices`), and
//!   `rich doctor` reports which root is in use. Later generations are fetched from the
//!   marketplace's `keys/` and accepted one at a time. The generations a
//!   root has reached are kept per root, not per location, so a location
//!   that withholds a newer `keys-N.json` (a stale mirror, a
//!   `RICH_MARKETPLACE` someone else chose) cannot bring back a key
//!   another location's chain has revoked.
use super::*;

use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::time::SystemTime;

use rich_ext::plugin_loading::{RuntimeKind, RuntimePlugin};
use rich_marketplace::{
    AcceptedIndex, AgentList, ArtifactChecker, CheckError, FetchError, Host, IndexError,
    InstallError, Installer, KeyChainError, KeySet, Kind, LOCKFILE_NAME, ListedVersion, Listing,
    ListingError, LockEntry, Lockfile, LockfileError, Request, Requires, ResolveError, Rotation,
    RotationKind, Tier, Transport, VerifiedIndex, VerifiedListing, VerifiedVersion,
    WasmExpectation, resolve, verify_index,
};
use serde_json::{Value, json};

#[path = "marketplace_publish.rs"]
mod publish;

#[path = "marketplace_stats.rs"]
mod stats;

#[cfg(feature = "interact")]
#[path = "marketplace_browse.rs"]
mod browse;

/// The marketplace a build uses when nothing else is named.
pub(crate) const DEFAULT_MARKETPLACE: &str =
    "https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-marketplace/main/";

/// This module's state file, beside the lockfile.
const STATE_NAME: &str = "marketplace.state.json";
const STATE_SCHEMA_VERSION: u64 = 1;

/// The most read of each marketplace file.
const MAX_INDEX_BYTES: u64 = 8 << 20;
const MAX_SIGNATURE_BYTES: u64 = 8 << 10;
const MAX_LISTING_BYTES: u64 = 1 << 20;
const MAX_KEYS_BYTES: u64 = 64 << 10;
/// Key generations walked in one refresh, so a hostile marketplace cannot
/// keep a client fetching.
const MAX_ROTATIONS: u64 = 64;

/// The subcommands, in the order help lists them.
pub(super) const COMMANDS: &[&str] = &[
    "search", "info", "install", "update", "remove", "list", "enable", "disable", "verify",
    "browse", "publish",
];

/// Whether the command line is `rich plugin …` (not `rich -p plugin`).
pub(super) fn requested(args: &[String]) -> bool {
    subcommand_word(args) == Some("plugin")
}

/// `rich plugin`'s help, registered with the root spec in `cli_spec`.
pub(crate) fn spec() -> rich_ext::cli_doc::CommandSpec {
    use rich_ext::cli_doc::{ArgSpec, CommandSpec};
    let common = || {
        vec![
            ArgSpec::option("marketplace").value_name("LOCATION").help(
                "The marketplace: an https:// base URL, or a directory or file:// URL laid out as \
                 the marketplace repository is (artifacts from its artifacts/HOST/PATH mirror, \
                 never the network); else RICH_MARKETPLACE, else the official one",
            ),
            ArgSpec::option("marketplace-keys").value_name("FILE").help(
                "Trust this keys-N.json instead of the keys compiled in; else \
                 RICH_MARKETPLACE_KEYS",
            ),
            ArgSpec::option("plugin-dir").value_name("DIR").help(
                "Install into DIR; else RICH_PLUGIN_DIR, else $XDG_DATA_HOME/rich/plugins \
                 (~/.local/share/rich/plugins)",
            ),
            ArgSpec::option("report")
                .value_name("FORMAT")
                .help("json: the result or error envelope on stderr, nothing on stdout"),
        ]
    };
    let with_common = |mut command: CommandSpec| {
        for arg in common() {
            command = command.arg(arg);
        }
        command
    };
    let id = || ArgSpec::positional("id").help("The package's id, as `search` shows it");
    let ids = || ArgSpec::positional("id").multiple(true).help("Package ids");
    let yes = || {
        ArgSpec::flag("yes")
            .short('y')
            .help("Install without asking (for scripts); the summary is still shown")
    };
    let publish_option =
        |name: &str, value: &str, help: &str| ArgSpec::option(name).value_name(value).help(help);
    CommandSpec::new("plugin")
        .about(
            "Find, install, update and check plugins and asset packs from the plugin marketplace: \
             a signed index, every file checked by SHA-256; an installed, enabled WASM plugin \
             loads on every run without --plugin, after its file is checked against the lockfile",
        )
        .usage(
            "plugin COMMAND [ARGS] [--marketplace LOCATION] [--marketplace-keys FILE] \
             [--plugin-dir DIR] [--report json]",
        )
        .subcommand(with_common(
            CommandSpec::new("search")
                .about(
                    "List the marketplace's packages, or those with every word of QUERY in their \
                     id, name, description, keywords, authors or capabilities; the tier shows as \
                     `✓ official`, `approved` or `community`, a maintainers' pick as \
                     `★ recommended`, and who authored each",
                )
                .usage("search [QUERY] [--kind KIND] [--tier TIER] [--recommended] [--sort id|downloads]")
                .arg(ArgSpec::positional("query").help("Words to look for, in any case"))
                .arg(
                    ArgSpec::option("kind")
                        .value_name("KIND")
                        .help("Only this kind: crate, wasm-plugin, micro-pack, theme or agent"),
                )
                .arg(
                    ArgSpec::option("tier")
                        .value_name("TIER")
                        .help(
                            "Only this tier: official (rs-rich's own), reviewed (shown as \
                             approved) or community",
                        ),
                )
                .arg(ArgSpec::flag("recommended").help(
                    "Only the maintainers' picks, marked `★ recommended`",
                ))
                .arg(ArgSpec::option("sort").value_name("ORDER").help(
                    "id (the default), or downloads: most downloaded first, from the \
                     marketplace's unsigned stats.json, with a Downloads column",
                ))
                .example("rich plugin search rot13", "Packages with a rot13 capability, say")
                .example("rich plugin search --kind theme --tier official", "rs-rich's own themes"),
        ))
        .subcommand(with_common(
            CommandSpec::new("info")
                .about("One package: its tier, source, versions, what loads here, for a crate the `cargo add` line, and its downloads, 👍/👎 and reviews link when the marketplace's stats.json is there (not signed, shown only)")
                .usage("info ID")
                .arg(id()),
        ))
        .subcommand(with_common(
            CommandSpec::new("install")
                .about(
                    "Show the tier, permissions and capabilities, ask, then download, check \
                     (size, SHA-256, the WASM manifest in the sandbox) and install; a crate is \
                     refused with its `cargo add` line",
                )
                .usage("install ID[@VERSION]... [--yes]")
                .arg(ArgSpec::positional("id").multiple(true).help(
                    "Package ids, each optionally @VERSION (the only way to get a pre-release)",
                ))
                .arg(yes())
                .example("rich plugin install shout", "The newest version this host loads")
                .example("rich plugin install shout@0.2.0 --yes", "Exactly 0.2.0, without asking"),
        ))
        .subcommand(with_common(
            CommandSpec::new("update")
                .about("Move installed packages (or those named) to the newest version this host loads, asking first; a yanked version is replaced")
                .usage("update [ID...] [--yes]")
                .arg(ids())
                .arg(yes()),
        ))
        .subcommand(with_common(
            CommandSpec::new("remove")
                .about("Uninstall packages: the lockfile entry, then the file")
                .usage("remove ID...")
                .arg(ids()),
        ))
        .subcommand(with_common(
            CommandSpec::new("list")
                .about("What is installed: version, kind, tier, enabled, whether the file still matches the lockfile, and yank reasons last seen; no network; with --report json, in the report's result on stderr (`rich plugins list` writes its JSON to stdout)")
                .usage("list"),
        ))
        .subcommand(with_common(
            CommandSpec::new("enable")
                .about("Load an installed package again on every run")
                .usage("enable ID...")
                .arg(ids()),
        ))
        .subcommand(with_common(
            CommandSpec::new("disable")
                .about("Keep a package installed but do not load it")
                .usage("disable ID...")
                .arg(ids()),
        ))
        .subcommand(with_common(
            CommandSpec::new("verify")
                .about(
                    "Check every installed file against the lockfile, and every installed \
                     version against the current index; yanked versions are reported with their \
                     reason; exits 4 when a file or listing does not match",
                )
                .usage("verify"),
        ))
        .subcommand(with_common(
            CommandSpec::new("browse")
                .about("The marketplace in a selector, with each package's provenance (tier, source, hash, permissions) beside the list; Enter installs, updates, removes, enables or disables")
                .usage("browse"),
        ))
        .subcommand(
            CommandSpec::new("publish")
                .about(
                    "Check a local package (a WASM plugin, a micro pack or a theme), compute its \
                     SHA-256 and size, and write its listing JSON for a pull request to the \
                     marketplace repository; no network",
                )
                .usage(
                    "publish FILE --url URL [--listing FILE | --license SPDX --repository URL \
                     [--description TEXT]] [--source-revision COMMIT] [--output FILE]",
                )
                .arg(ArgSpec::positional("file").help("The .wasm, .zip/.richmicro or .ini/.theme file"))
                .arg(publish_option("url", "URL", "Where the file will be downloaded from (https://, ending in its extension)"))
                .arg(publish_option("listing", "FILE", "An existing listing to add this version to (it is rewritten unless --output is given)"))
                .arg(publish_option("output", "FILE", "Where to write the listing (default packages/ID.json)"))
                .arg(publish_option("source-revision", "COMMIT", "The full Git commit the artifact was built from (required for a WASM plugin)"))
                .arg(publish_option("id", "ID", "A theme's id (default: the file name); for a plugin or pack, checked against its manifest"))
                .arg(publish_option("version", "VERSION", "A theme's version; for a plugin or pack, checked against its manifest"))
                .arg(publish_option("name", "TEXT", "The human-readable name (default: the id)"))
                .arg(publish_option("description", "TEXT", "One line on what it adds (default: a WASM plugin's or micro pack's own)"))
                .arg(publish_option("tier", "TIER", "community (the default), reviewed or official; raising it needs a maintainer"))
                .arg(publish_option("license", "SPDX", "The SPDX license expression (default: a micro pack's pack.json license)"))
                .arg(publish_option("repository", "URL", "The source repository, https://"))
                .arg(publish_option("homepage", "URL", "A homepage, https://"))
                .arg(publish_option("author", "NAME", "An author; repeatable"))
                .arg(publish_option("keyword", "WORD", "A search keyword; repeatable, at most 8"))
                .arg(publish_option("published", "DATE", "The listing date, YYYY-MM-DD (default: today, UTC)"))
                .example(
                    "rich plugin publish shout.wasm --url https://github.com/me/shout/releases/download/v0.2.0/shout.wasm --source-revision $(git rev-parse HEAD) --license MIT --repository https://github.com/me/shout",
                    "A new listing, packages/shout.json",
                )
                .example(
                    "rich plugin publish shout.wasm --url URL --source-revision COMMIT --listing packages/shout.json",
                    "Add a version to an existing listing",
                ),
        )
        .section(
            "On the web",
            format!(
                "The marketplace's own site, {MARKETPLACE_SITE}, searches and filters the same \
                 signed index in a browser; so does the docs site's Marketplace page, \
                 {MARKETPLACE_PAGE}. Both only show it: `rich plugin install` checks the \
                 signature."
            ),
        )
        .section(
            "Environment",
            "- RICH_MARKETPLACE: the marketplace, as --marketplace\n\
             - RICH_MARKETPLACE_KEYS: a keys-N.json to trust, as --marketplace-keys\n\
             - RICH_PLUGIN_DIR: the install directory, as --plugin-dir; also where every run \
             looks for installed plugins",
        )
}

// ---------------------------------------------------------------------------
// Failures and their exit classes.
// ---------------------------------------------------------------------------

/// A failure, with the exit class it reports.
#[derive(Debug)]
pub(crate) struct Failure {
    pub class: ExitClass,
    pub message: String,
    /// Why, within the class, for the report's `error.kind`
    /// (`verification`, `rollback`, `expired`, `mismatch`).
    pub kind: Option<&'static str>,
}

pub(crate) type Outcome<T> = Result<T, Failure>;

pub(crate) fn usage(message: impl Into<String>) -> Failure {
    Failure {
        class: ExitClass::Usage,
        message: message.into(),
        kind: None,
    }
}

pub(crate) fn input(message: impl Into<String>) -> Failure {
    Failure {
        class: ExitClass::Input,
        message: message.into(),
        kind: None,
    }
}

pub(crate) fn data(message: impl Into<String>) -> Failure {
    Failure {
        class: ExitClass::Data,
        message: message.into(),
        kind: None,
    }
}

impl Failure {
    /// This failure with `error.kind` set to `kind`.
    fn kind(mut self, kind: &'static str) -> Self {
        self.kind = Some(kind);
        self
    }
}

/// `data`, with `kind` when there is one.
fn data_kind(message: String, kind: Option<&'static str>) -> Failure {
    Failure {
        kind,
        ..data(message)
    }
}

fn index_failure(error: IndexError) -> Failure {
    let kind = match &error {
        IndexError::Signature(_)
        | IndexError::TrustedComment(_)
        | IndexError::SerialMismatch { .. } => Some("verification"),
        IndexError::Rollback { .. } | IndexError::SerialReused { .. } => Some("rollback"),
        IndexError::Expired { .. } => Some("expired"),
        _ => None,
    };
    data_kind(format!("marketplace index refused: {error}"), kind)
}

fn keys_failure(error: KeyChainError) -> Failure {
    let kind = match &error {
        KeyChainError::Signature { .. }
        | KeyChainError::GenerationOrder { .. }
        | KeyChainError::MainSignatureRequired { .. }
        | KeyChainError::BackupReplacedWithoutMain { .. } => Some("verification"),
        _ => None,
    };
    data_kind(format!("marketplace keys refused: {error}"), kind)
}

fn listing_failure(error: ListingError) -> Failure {
    match error {
        ListingError::NotInIndex(id) => usage(format!(
            "no package {:?} in the marketplace",
            controls::shown(&id)
        )),
        ListingError::HashMismatch { .. } | ListingError::IdMismatch { .. } => {
            data(error.to_string()).kind("verification")
        }
        other => data(other.to_string()),
    }
}

fn resolve_failure(error: ResolveError) -> Failure {
    match error {
        ResolveError::NoSuchVersion { .. } => usage(error.to_string()),
        other => data(other.to_string()),
    }
}

fn fetch_failure(error: FetchError) -> Failure {
    match error {
        FetchError::TooLarge { .. } | FetchError::NotHttps { .. } => data(error.to_string()),
        other => input(other.to_string()),
    }
}

fn lockfile_failure(error: LockfileError) -> Failure {
    match error {
        LockfileError::Io { .. } => input(error.to_string()),
        LockfileError::NotInstalled(_) => usage(error.to_string()),
        other => data(other.to_string()),
    }
}

fn install_failure(error: InstallError) -> Failure {
    match error {
        InstallError::NotInstallable { .. } => usage(error.to_string()),
        InstallError::Index(e) => index_failure(e),
        InstallError::Listing(e) => listing_failure(e),
        InstallError::Resolve(e) => resolve_failure(e),
        InstallError::Fetch(e) => fetch_failure(e),
        InstallError::Lockfile(e) => lockfile_failure(e),
        InstallError::SizeMismatch { .. }
        | InstallError::HashMismatch { .. }
        | InstallError::OtherIndex { .. } => data(error.to_string()).kind("verification"),
        other => data(other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// The command line.
// ---------------------------------------------------------------------------

/// What `rich plugin …` was asked.
#[derive(Debug, Default)]
pub(crate) struct Options {
    pub command: String,
    pub positionals: Vec<String>,
    pub json: bool,
    pub no_color: bool,
    pub yes: bool,
    pub marketplace: Option<String>,
    pub plugin_dir: Option<PathBuf>,
    pub keys: Option<PathBuf>,
    /// `search --sort`: `id` or `downloads`.
    pub sort: Option<String>,
    /// `search --kind KIND`.
    pub kind: Option<Kind>,
    /// `search --tier TIER`.
    pub tier: Option<Tier>,
    /// `search --recommended`.
    pub recommended: bool,
    /// `publish`'s options, by name without `--`; repeatable ones keep
    /// every value.
    pub publish: BTreeMap<&'static str, Vec<String>>,
}

/// `publish`'s options that take a value.
const PUBLISH_OPTIONS: &[&str] = &[
    "--url",
    "--listing",
    "--output",
    "--id",
    "--name",
    "--description",
    "--tier",
    "--license",
    "--repository",
    "--homepage",
    "--source-revision",
    "--version",
    "--published",
    "--author",
    "--keyword",
];

fn parse(args: &[String]) -> Outcome<Options> {
    let mut options = Options::default();
    let mut words = Vec::new();
    let mut iter = args.iter();
    let mut no_color = None;
    let mut kind = None;
    while let Some(arg) = iter.next() {
        let mut value = |name: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| usage(format!("{name} requires a value")))
        };
        match arg.as_str() {
            "--marketplace" => options.marketplace = Some(value(arg)?),
            "--plugin-dir" => options.plugin_dir = Some(fs_path(&value(arg)?)),
            "--marketplace-keys" => options.keys = Some(fs_path(&value(arg)?)),
            "--sort" => {
                let order = value(arg)?;
                if !matches!(order.as_str(), "id" | "downloads") {
                    return Err(usage(format!(
                        "unknown --sort {:?} (id, downloads)",
                        controls::shown(&order)
                    )));
                }
                options.sort = Some(order);
            }
            "--kind" => kind = Some(value(arg)?),
            "--recommended" => options.recommended = true,
            "--report" => {
                options.json = match value(arg)?.as_str() {
                    "json" => true,
                    "human" => false,
                    other => {
                        return Err(usage(format!(
                            "unknown report format {other:?} (human, json)"
                        )));
                    }
                }
            }
            "--machine-json" => options.json = true,
            "--yes" | "-y" => options.yes = true,
            "--no-color" => no_color = Some(true),
            "--color" => no_color = Some(false),
            "--" => words.extend(iter.by_ref().cloned()),
            other if other.starts_with("--") => {
                match PUBLISH_OPTIONS.iter().find(|known| **known == other) {
                    Some(known) => {
                        let v = value(other)?;
                        options.publish.entry(&known[2..]).or_default().push(v);
                    }
                    None => {
                        return Err(usage(format!(
                            "unexpected argument {:?}; see `rich plugin --help`",
                            controls::shown(other)
                        )));
                    }
                }
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(usage(format!(
                    "unexpected argument {:?}; see `rich plugin --help`",
                    controls::shown(other)
                )));
            }
            _ => words.push(arg.clone()),
        }
    }
    // The first word is `plugin` itself.
    let mut words = words.into_iter().skip(1);
    options.command = words.next().unwrap_or_default();
    options.positionals = words.collect();
    if options.command.is_empty() {
        return Err(usage(format!(
            "rich plugin needs a command: {}",
            COMMANDS.join(", ")
        )));
    }
    if !COMMANDS.contains(&options.command.as_str()) {
        return Err(usage(format!(
            "unknown command {:?}; commands: {} (`rich plugins` lists what this run has loaded)",
            controls::shown(&options.command),
            COMMANDS.join(", ")
        )));
    }
    if options.sort.is_some() && options.command != "search" {
        return Err(usage("--sort only applies to `rich plugin search`"));
    }
    // `search` takes `--kind` and `--tier`; `--tier` is also publish's.
    if let Some(name) = kind {
        if options.command != "search" {
            return Err(usage("--kind only applies to `rich plugin search`"));
        }
        options.kind = Some(Kind::parse(&name).ok_or_else(|| {
            usage(format!(
                "unknown kind {:?} (crate, wasm-plugin, micro-pack, theme, agent)",
                controls::shown(&name)
            ))
        })?);
    }
    if options.recommended && options.command != "search" {
        return Err(usage("--recommended only applies to `rich plugin search`"));
    }
    if options.command == "search"
        && let Some(name) = options.publish.remove("tier").and_then(|mut v| v.pop())
    {
        options.tier = Some(Tier::parse(&name).ok_or_else(|| {
            usage(format!(
                "unknown tier {:?} (official, reviewed, community)",
                controls::shown(&name)
            ))
        })?);
    }
    if options.command != "publish" && !options.publish.is_empty() {
        let names: Vec<String> = options.publish.keys().map(|k| format!("--{k}")).collect();
        return Err(usage(format!(
            "{} only apply to `rich plugin publish`",
            names.join(", ")
        )));
    }
    let env_no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    options.no_color = no_color.unwrap_or(env_no_color);
    Ok(options)
}

pub(super) fn dispatch(args: &[String]) -> ExitCode {
    let json = wants_json_report(args);
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help" || arg == "-h")
    {
        let no_color = cli_spec::no_color_requested(args);
        let sub = args
            .iter()
            .find(|arg| COMMANDS.contains(&arg.as_str()))
            .map(String::as_str);
        let mut path = vec!["plugin"];
        path.extend(sub);
        if let Some(help) = cli_spec::subcommand_help(&path, no_color) {
            authoring::out(&format!("{help}\n"));
        }
        return ExitCode::SUCCESS;
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(failure) => return emit_error(json, failure.class, &failure.message),
    };
    let result = match options.command.as_str() {
        "search" => search(&options),
        "info" => info(&options),
        "install" => install(&options),
        "update" => update(&options),
        "remove" => remove(&options),
        "list" => list(&options),
        "enable" => set_enabled(&options, true),
        "disable" => set_enabled(&options, false),
        "verify" => verify(&options),
        "publish" => publish::run(&options),
        #[cfg(feature = "interact")]
        "browse" => browse::run(&options),
        #[cfg(not(feature = "interact"))]
        "browse" => Err(usage(
            "`rich plugin browse` needs a build with the interact feature; use `rich plugin \
             search` and `rich plugin info`",
        )),
        _ => unreachable!("checked by parse"),
    };
    finish(&options, result)
}

/// What a command did: the text for a person, and the `result` object of
/// the JSON envelope.
pub(crate) struct Done {
    pub text: String,
    pub result: Value,
    /// Set when the command ran but found problems (`verify`): reported
    /// with this class, `ok: false`, and the result still included.
    pub problem: Option<Failure>,
    /// The user declined: exit 1.
    pub declined: bool,
}

impl Done {
    pub(crate) fn new(text: String, result: Value) -> Self {
        Done {
            text,
            result,
            problem: None,
            declined: false,
        }
    }
}

/// What a run says beside its result: on standard error (`rich: note:`),
/// or with `--report json` in the report's `notices`, so standard error
/// stays one JSON document (the shared sink, [`crate::report::notice`]).
fn notice(options: &Options, message: String) {
    crate::report::set_json(options.json);
    crate::report::notice(crate::report::Level::Note, message);
}

/// A warning: on standard error (`rich: warning:`), or with `--report json`
/// in the report's `notices`, as [`notice`] does.
fn warn(options: &Options, message: String) {
    crate::report::set_json(options.json);
    crate::report::warn(message);
}

/// The envelope of a failure, with `error.kind` when the failure says why.
fn failure_envelope(failure: &Failure) -> crate::report::Envelope {
    crate::report::Envelope::failure(failure.class.name(), failure.class.code(), &failure.message)
        .kind(failure.kind)
}

fn finish(options: &Options, result: Outcome<Done>) -> ExitCode {
    crate::report::set_json(options.json);
    match result {
        Err(failure) if options.json => {
            crate::report::record(failure_envelope(&failure));
            failure.class.exit_code()
        }
        Err(failure) => {
            crate::emit_failure(options.json, failure.class, failure.kind, &failure.message)
        }
        Ok(done) => {
            if !options.json {
                authoring::out(&done.text);
            }
            if done.declined {
                let message = "cancelled; nothing was installed";
                if options.json {
                    crate::report::record(
                        crate::report::Envelope::failure(
                            ExitClass::Cancelled.name(),
                            ExitClass::Cancelled.code(),
                            message,
                        )
                        .result(done.result),
                    );
                } else {
                    eprintln!("rich: {message}");
                }
                return ExitClass::Cancelled.exit_code();
            }
            match done.problem {
                Some(failure) => {
                    if options.json {
                        crate::report::record(failure_envelope(&failure).result(done.result));
                    } else {
                        eprintln!("rich: {}", controls::shown(&failure.message));
                    }
                    failure.class.exit_code()
                }
                None => {
                    if options.json {
                        crate::report::record(crate::report::Envelope::success(done.result));
                    }
                    ExitCode::SUCCESS
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The install directory and this module's state.
// ---------------------------------------------------------------------------

/// The install directory: `explicit`, else rs-rich-marketplace's rule for
/// the user's directory (`RICH_PLUGIN_DIR`, else the platform's data
/// directory), which Cornacai shares.
pub(crate) fn plugin_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(dir.to_path_buf());
    }
    rich_marketplace::InstallDir::from_env().map(|dir| dir.root().to_path_buf())
}

fn require_dir(options: &Options) -> Outcome<PathBuf> {
    plugin_dir(options.plugin_dir.as_deref()).ok_or_else(|| {
        usage("no install directory: set HOME, RICH_PLUGIN_DIR or pass --plugin-dir DIR")
    })
}

/// The last index accepted under a trust root, and the id of the main key
/// that signed it: the memory counts only until that key is revoked.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RootMemory {
    index: AcceptedIndex,
    /// `None` when a release before 0.1.2 wrote it.
    key: Option<String>,
}

/// The one of `memories` that holds under `keys`: of those whose key is not
/// revoked, the highest serial, the last one on a tie. When every one's key
/// is, one of them, which [`is_revoked`] says.
fn newest(memories: &[RootMemory], keys: &KeySet) -> Option<RootMemory> {
    memories
        .iter()
        .max_by_key(|memory| (!is_revoked(memory, keys), memory.index.serial))
        .cloned()
}

/// Whether the key that signed `memory`'s index has been revoked since: its
/// serial does not bind the key after it.
fn is_revoked(memory: &RootMemory, keys: &KeySet) -> bool {
    keys.revoked()
        .iter()
        .any(|id| memory.key.as_ref() == Some(&id.to_string()))
}

/// What one marketplace served last.
#[derive(Clone, Debug, Default, PartialEq)]
struct MarketState {
    accepted: Option<AcceptedIndex>,
}

/// One key generation accepted after a trust root, as fetched: its
/// `keys-N.json` and its signatures, so it is verified again (from the
/// root, in order) each time it is read back.
#[derive(Clone, Debug, PartialEq)]
struct CachedRotation {
    keys_json: String,
    main_signature: Option<String>,
    backup_signature: String,
}

impl CachedRotation {
    fn rotation(&self) -> Rotation<'_> {
        Rotation::new(self.keys_json.as_bytes(), &self.backup_signature)
            .main_signature(self.main_signature.as_deref())
    }
}

/// `marketplace.state.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct State {
    disabled: Vec<String>,
    /// The last index accepted under each trust root, by the root's main
    /// key id, whatever location served it: the rollback memory.
    accepted: BTreeMap<String, RootMemory>,
    /// The last index accepted from each location, as releases before 0.1.0
    /// kept it: read, used once when its location is next opened (moved to
    /// its root then), and written back until it is.
    markets: BTreeMap<String, MarketState>,
    /// The generations accepted after each trust root, by the root's main
    /// key id, whatever location served them.
    chains: BTreeMap<String, Vec<CachedRotation>>,
    /// The yank reason last seen for an installed version: `(version, reason)`.
    yanked: BTreeMap<String, (String, String)>,
    /// Top-level keys this release does not know (a later one's), kept as
    /// they were on rewrite, so an older `rich` never drops a newer one's
    /// rollback memory (#963 item 7).
    unknown: serde_json::Map<String, Value>,
    /// The file's `schema_version` is newer than this release's: what it
    /// knows is read (installed packages still load), and writes are
    /// refused.
    newer: Option<u64>,
}

/// The keys `State` reads and writes; any other top-level key is kept.
const STATE_KEYS: &[&str] = &[
    "schema_version",
    "disabled",
    "accepted",
    "marketplaces",
    "key_chains",
    "yanked",
];

impl State {
    fn path(dir: &Path) -> PathBuf {
        dir.join(STATE_NAME)
    }

    /// Read the state; a missing file is the empty state.
    pub(crate) fn load(dir: &Path) -> Outcome<State> {
        let path = State::path(dir);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(input(format!("{}: {e}", path.display()))),
        };
        State::parse(&bytes, &path.display().to_string())
    }

    /// The state in `bytes`, the file `label` names.
    pub(crate) fn parse(bytes: &[u8], label: &str) -> Outcome<State> {
        let bad = |why: &str| data(format!("{label}: {why}"));
        let value: Value = serde_json::from_slice(bytes).map_err(|e| bad(&e.to_string()))?;
        let newer = match value.get("schema_version").and_then(Value::as_u64) {
            Some(STATE_SCHEMA_VERSION) => None,
            Some(version) if version > STATE_SCHEMA_VERSION => Some(version),
            _ => return Err(bad("unsupported or missing schema_version")),
        };
        let strings = |v: Option<&Value>| -> Vec<String> {
            v.and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut state = State {
            disabled: strings(value.get("disabled")),
            newer,
            unknown: value
                .as_object()
                .map(|object| {
                    object
                        .iter()
                        .filter(|(key, _)| !STATE_KEYS.contains(&key.as_str()))
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default(),
            ..State::default()
        };
        if let Some(markets) = value.get("marketplaces").and_then(Value::as_object) {
            for (location, market) in markets {
                let accepted = match (
                    market.get("serial").and_then(Value::as_u64),
                    market.get("sha256").and_then(Value::as_str),
                ) {
                    (Some(serial), Some(sha256)) => Some(AcceptedIndex {
                        serial,
                        sha256: sha256.to_string(),
                    }),
                    _ => None,
                };
                // A `keys` value here (before 0.0.24) cannot be verified
                // again, so it is not read: the chain is fetched once more.
                state
                    .markets
                    .insert(location.clone(), MarketState { accepted });
            }
        }
        if let Some(accepted) = value.get("accepted").and_then(Value::as_object) {
            for (root, index) in accepted {
                if let (Some(serial), Some(sha256)) = (
                    index.get("serial").and_then(Value::as_u64),
                    index.get("sha256").and_then(Value::as_str),
                ) {
                    state.accepted.insert(
                        root.clone(),
                        RootMemory {
                            index: AcceptedIndex {
                                serial,
                                sha256: sha256.to_string(),
                            },
                            key: index.get("key").and_then(Value::as_str).map(str::to_string),
                        },
                    );
                }
            }
        }
        if let Some(chains) = value.get("key_chains").and_then(Value::as_object) {
            for (root, chain) in chains {
                let Some(chain) = chain.as_array() else {
                    continue;
                };
                // Read as written; `open` verifies it from the root.
                let chain: Option<Vec<CachedRotation>> = chain
                    .iter()
                    .map(|entry| {
                        Some(CachedRotation {
                            keys_json: entry.get("keys")?.as_str()?.to_string(),
                            main_signature: match entry.get("main_signature") {
                                None | Some(Value::Null) => None,
                                Some(v) => Some(v.as_str()?.to_string()),
                            },
                            backup_signature: entry.get("backup_signature")?.as_str()?.to_string(),
                        })
                    })
                    .collect();
                if let Some(chain) = chain {
                    state.chains.insert(root.clone(), chain);
                }
            }
        }
        if let Some(yanked) = value.get("yanked").and_then(Value::as_object) {
            for (id, entry) in yanked {
                if let (Some(version), Some(reason)) = (
                    entry.get("version").and_then(Value::as_str),
                    entry.get("reason").and_then(Value::as_str),
                ) {
                    state
                        .yanked
                        .insert(id.clone(), (version.to_string(), reason.to_string()));
                }
            }
        }
        Ok(state)
    }

    pub(crate) fn to_json(&self) -> String {
        let mut markets = serde_json::Map::new();
        for (location, market) in &self.markets {
            let mut entry = serde_json::Map::new();
            if let Some(accepted) = &market.accepted {
                entry.insert("serial".into(), json!(accepted.serial));
                entry.insert("sha256".into(), json!(accepted.sha256));
            }
            markets.insert(location.clone(), Value::Object(entry));
        }
        let chains: serde_json::Map<String, Value> = self
            .chains
            .iter()
            .map(|(root, chain)| {
                let entries = chain
                    .iter()
                    .map(|c| {
                        json!({
                            "keys": c.keys_json,
                            "main_signature": c.main_signature,
                            "backup_signature": c.backup_signature,
                        })
                    })
                    .collect();
                (root.clone(), Value::Array(entries))
            })
            .collect();
        let yanked: serde_json::Map<String, Value> = self
            .yanked
            .iter()
            .map(|(id, (version, reason))| {
                (id.clone(), json!({"version": version, "reason": reason}))
            })
            .collect();
        let accepted: serde_json::Map<String, Value> = self
            .accepted
            .iter()
            .map(|(root, RootMemory { index, key })| {
                let mut entry = json!({"serial": index.serial, "sha256": index.sha256});
                if let Some(key) = key {
                    entry["key"] = json!(key);
                }
                (root.clone(), entry)
            })
            .collect();
        let mut value = json!({
            "schema_version": STATE_SCHEMA_VERSION,
            "disabled": self.disabled,
            "accepted": accepted,
            "marketplaces": markets,
            "key_chains": chains,
            "yanked": yanked,
        });
        if let Some(object) = value.as_object_mut() {
            for (key, unknown) in &self.unknown {
                object.insert(key.clone(), unknown.clone());
            }
        }
        serde_json::to_string_pretty(&value).unwrap_or_default() + "\n"
    }

    /// Refused when the file is of a newer schema, which this release never
    /// writes: a command that changes installed packages checks this before
    /// it changes anything, so a refusal leaves them as they were.
    pub(crate) fn writable(&self, dir: &Path) -> Outcome<()> {
        match self.newer {
            Some(version) => Err(input(format!(
                "{}: schema_version {version} needs a newer rich (this one writes \
                 {STATE_SCHEMA_VERSION}); installed packages still load, but rich plugin cannot \
                 change them",
                State::path(dir).display()
            ))),
            None => Ok(()),
        }
    }

    /// Write the state back, keeping the keys this release does not know.
    /// A file of a newer schema is never written: it needs a newer rich.
    pub(crate) fn save(&self, dir: &Path) -> Outcome<()> {
        self.writable(dir)?;
        write_atomically(&State::path(dir), self.to_json().as_bytes())
            .map_err(|e| input(format!("{}: {e}", State::path(dir).display())))
    }

    pub(crate) fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.iter().any(|d| d == id)
    }

    fn set_enabled(&mut self, id: &str, enabled: bool) {
        self.disabled.retain(|d| d != id);
        if !enabled {
            self.disabled.push(id.to_string());
            self.disabled.sort();
        }
    }

    /// Remember whether the installed `version` of `id` is yanked.
    fn note_yank(&mut self, id: &str, version: &str, listed: Option<&ListedVersion>) {
        match listed.and_then(|v| v.yanked()) {
            Some(reason) => {
                self.yanked
                    .insert(id.to_string(), (version.to_string(), reason.to_string()));
            }
            None => {
                self.yanked.remove(id);
            }
        }
    }

    fn yank_reason(&self, entry: &LockEntry) -> Option<&str> {
        self.yanked
            .get(entry.id())
            .filter(|(version, _)| *version == entry.version().to_string())
            .map(|(_, reason)| reason.as_str())
    }
}

/// Write `bytes` to `path` through a temporary file beside it. A directory
/// it creates is private on Unix (mode 700): the install directory holds
/// the lockfile and this state, which say what is trusted.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    rich_marketplace::create_private_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = dir.join(format!(".{name}.{}.partial", std::process::id()));
    let result = std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

// ---------------------------------------------------------------------------
// The marketplace: where it is, its keys, its index and its listings.
// ---------------------------------------------------------------------------

/// Where the marketplace is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Location {
    /// A directory laid out as the marketplace repository is.
    Local(PathBuf),
    /// An `https://` base URL, ending in `/`.
    Remote(String),
}

impl Location {
    fn parse(text: &str) -> Outcome<Location> {
        if let Some(rest) = text.strip_prefix("file://") {
            // `file:///abs/path`, or `file://localhost/abs/path`.
            let path = rest.strip_prefix("localhost").unwrap_or(rest);
            if path.is_empty() {
                return Err(usage("--marketplace file:// needs a path"));
            }
            return Ok(Location::Local(PathBuf::from(percent_decode(path))));
        }
        if text.starts_with("https://") {
            let mut base = text.to_string();
            if !base.ends_with('/') {
                base.push('/');
            }
            return Ok(Location::Remote(base));
        }
        if text.contains("://") {
            return Err(usage(format!(
                "marketplace {:?}: only https:// URLs, file:// URLs and directories are allowed",
                controls::shown(text)
            )));
        }
        Ok(Location::Local(fs_path(text)))
    }

    /// The key it is remembered under.
    fn key(&self) -> String {
        match self {
            Location::Local(path) => {
                let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                format!("file://{}", path.display())
            }
            Location::Remote(url) => url.clone(),
        }
    }

    fn shown(&self) -> String {
        match self {
            Location::Local(path) => path.display().to_string(),
            Location::Remote(url) => url.clone(),
        }
    }

    /// Read `relative` (`index.json`, `packages/ID.json`, …), at most
    /// `max` bytes. `None` when it is not there.
    fn fetch(&self, relative: &str, max: u64) -> Outcome<Option<Vec<u8>>> {
        match self {
            Location::Local(root) => {
                let path = relative
                    .split('/')
                    .fold(root.clone(), |path, part| path.join(part));
                read_bounded(&path, max).map_err(fetch_failure)
            }
            Location::Remote(base) => {
                #[cfg(feature = "fetch")]
                {
                    let url = format!("{base}{relative}");
                    match rich_marketplace::HttpsTransport::new().get(&url, max) {
                        Ok(bytes) => Ok(Some(bytes)),
                        Err(FetchError::Status { status: 404, .. }) => Ok(None),
                        Err(error) => Err(fetch_failure(error)),
                    }
                }
                #[cfg(not(feature = "fetch"))]
                {
                    let _ = (base, relative, max);
                    Err(usage(
                        "this build has no network access (the fetch feature); pass \
                         --marketplace DIR for a local marketplace",
                    ))
                }
            }
        }
    }

    /// Where artifacts come from: the network for a remote marketplace, the
    /// `artifacts/` mirror for a local one.
    fn transport(&self) -> Outcome<ArtifactTransport> {
        match self {
            Location::Local(root) => Ok(ArtifactTransport::Mirror(root.join("artifacts"))),
            #[cfg(feature = "fetch")]
            Location::Remote(_) => Ok(ArtifactTransport::Https(
                rich_marketplace::HttpsTransport::new(),
            )),
            #[cfg(not(feature = "fetch"))]
            Location::Remote(_) => Err(usage(
                "this build has no network access (the fetch feature); pass --marketplace DIR \
                 for a local marketplace",
            )),
        }
    }
}

/// `%XX` escapes in a `file://` URL's path.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(high << 4 | low);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read a local file of at most `max` bytes; `None` when it is missing.
fn read_bounded(path: &Path, max: u64) -> Result<Option<Vec<u8>>, FetchError> {
    use std::io::Read;
    let url = path.display().to_string();
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(FetchError::transport(url, e));
        }
    };
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| FetchError::transport(url.clone(), e))?;
    if bytes.len() as u64 > max {
        return Err(FetchError::TooLarge { url, limit: max });
    }
    Ok(Some(bytes))
}

/// Downloads artifacts.
pub(crate) enum ArtifactTransport {
    /// `https://HOST/PATH` read from `DIR/HOST/PATH`: a local marketplace's
    /// mirror. Nothing outside it, and no network.
    Mirror(PathBuf),
    #[cfg(feature = "fetch")]
    Https(rich_marketplace::HttpsTransport),
}

impl Transport for ArtifactTransport {
    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, FetchError> {
        rich_marketplace::require_https(url)?;
        match self {
            ArtifactTransport::Mirror(root) => {
                let not_found = || FetchError::NotFound {
                    url: url.to_string(),
                };
                let rest = &url["https://".len()..];
                let rest = rest.split(['?', '#']).next().unwrap_or(rest);
                let mut path = root.clone();
                for part in rest.split('/') {
                    if part.is_empty()
                        || part == "."
                        || part == ".."
                        || part.contains(['\\', ':', '\0'])
                    {
                        return Err(not_found());
                    }
                    path.push(part);
                }
                read_bounded(&path, max_bytes)
                    .map_err(|error| match error {
                        FetchError::TooLarge { limit, .. } => FetchError::TooLarge {
                            url: url.to_string(),
                            limit,
                        },
                        other => other,
                    })?
                    .ok_or_else(not_found)
            }
            #[cfg(feature = "fetch")]
            ArtifactTransport::Https(transport) => transport.get(url, max_bytes),
        }
    }
}

/// rs-rich-plugin-api's crate version in this build, which a crate
/// listing's `requires.plugin_api` is matched against. The crate exports no
/// constant for it, so it is restated; a test checks it against the
/// manifest.
pub(crate) const PLUGIN_API_CRATE_VERSION: &str = "0.1.2";

/// This build as the marketplace sees it: rs-rich-plugin-api's version,
/// its runtime ABI and the WASM capability kinds that ABI knows, passed to
/// rs-rich-marketplace (which names none of the host's crates).
pub(crate) fn host() -> Host {
    use rich_ext::plugin::abi::{ABI_MAJOR, ABI_MINOR, CapabilityKind};
    Host::new(
        rich_marketplace::semver::Version::parse(PLUGIN_API_CRATE_VERSION).expect("a version"),
        (ABI_MAJOR, ABI_MINOR),
        CapabilityKind::ALL.iter().map(|kind| kind.as_str()),
    )
}

/// The marketplace named by `options`.
fn location(options: &Options) -> Outcome<Location> {
    let text = options
        .marketplace
        .clone()
        .or_else(|| {
            std::env::var("RICH_MARKETPLACE")
                .ok()
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_MARKETPLACE.to_string());
    Location::parse(&text)
}

/// Where the trust root comes from, when it is not the compiled one.
fn trust_root_file(options: Option<&Options>) -> Option<(&'static str, PathBuf)> {
    if let Some(path) = options.and_then(|o| o.keys.clone()) {
        return Some(("--marketplace-keys", path));
    }
    std::env::var_os("RICH_MARKETPLACE_KEYS")
        .filter(|v| !v.is_empty())
        .map(|path| ("RICH_MARKETPLACE_KEYS", PathBuf::from(path)))
}

/// Read the trust root in `path`.
fn read_trust_root(path: &Path) -> Outcome<KeySet> {
    let bytes = std::fs::read(path)
        .map_err(|e| input(format!("marketplace keys {}: {e}", path.display())))?;
    KeySet::from_json(&bytes).map_err(|e| data(format!("marketplace keys {}: {e}", path.display())))
}

/// The trust root: `--marketplace-keys`, `RICH_MARKETPLACE_KEYS`, or the
/// compiled-in keys. A root that is not the official one (a private
/// marketplace's, a test's) is said on every run, so one set in the
/// environment is never in use unseen.
fn trust_root(options: &Options) -> Outcome<KeySet> {
    let Some((source, path)) = trust_root_file(Some(options)) else {
        return Ok(KeySet::official());
    };
    let keys = read_trust_root(&path)?;
    if !is_official_root(&keys) {
        notice(
            options,
            format!(
                "trusting the marketplace keys in {} (from {source}; main key {}), not the \
                 official keys built into rich",
                controls::shown(&path.display().to_string()),
                keys.main().id()
            ),
        );
    }
    Ok(keys)
}

/// Whether `keys` is the official trust root compiled into rich: every key
/// of it, main and backup, is the official root's own (the public keys,
/// not only their ids). The `rich plugin` notice and `rich doctor` both
/// decide with this.
fn is_official_root(keys: &KeySet) -> bool {
    let official = KeySet::official();
    keys.main() == official.main() && keys.backup() == official.backup()
}

/// `rich doctor`'s report of the marketplace trust root, from the
/// environment (doctor takes no `--marketplace-keys`).
pub(crate) fn trust_root_report() -> Value {
    let official = KeySet::official();
    match trust_root_file(None) {
        None => json!({
            "source": "official",
            "official": true,
            "main_key": official.main().id().to_string(),
        }),
        Some((source, path)) => {
            let mut report = json!({"source": source, "path": path.display().to_string()});
            match read_trust_root(&path) {
                Ok(keys) => {
                    report["official"] = json!(is_official_root(&keys));
                    report["main_key"] = json!(keys.main().id().to_string());
                    report["generation"] = json!(keys.generation());
                }
                Err(failure) => {
                    report["official"] = json!(false);
                    report["error"] = json!(failure.message);
                }
            }
            report
        }
    }
}

/// An opened marketplace: its location and its verified index.
pub(crate) struct Market {
    pub location: Location,
    pub index: VerifiedIndex,
}

/// Open the marketplace: walk its key chain from the trust root (or the
/// newest generation already verified), then verify `index.json` against
/// the last index accepted from it, and remember both. Each generation is
/// remembered as soon as it verifies, whatever is wrong with what follows.
pub(crate) fn open(options: &Options, dir: &Path, state: &mut State) -> Outcome<Market> {
    let location = location(options)?;
    let key = location.key();
    let root = trust_root(options)?;
    let root_id = root.main().id().to_string();
    // The last index accepted under this root, from any location. A
    // location's own memory from before 0.1.0 is taken into account once
    // (`newest`), and then moved to the root.
    let legacy = state
        .markets
        .get(&key)
        .and_then(|m| m.accepted.clone())
        .map(|index| RootMemory {
            index,
            // Before 0.1.0 the marketplace had only its first main key.
            key: Some(root_id.clone()),
        });
    let mut memories: Vec<RootMemory> = legacy
        .into_iter()
        .chain(state.accepted.get(&root_id).cloned())
        .collect();
    // The generations already accepted after this root, from any location,
    // verified again from the root: the state file can only take the walk
    // back to the root, never add a key.
    let (mut keys, mut chain) = match replay(&root, state.chains.get(&root_id)) {
        Ok(replayed) => replayed,
        Err(why) => {
            crate::report::warn(format!(
                "the key chain cached in {} does not verify from the trust root ({why}); it \
                 is ignored and fetched again",
                State::path(dir).display()
            ));
            // Dropped now, whatever the index below turns out to be.
            state.chains.remove(&root_id);
            let _ = state.save(dir);
            (root.clone(), Vec::new())
        }
    };
    // 0.1.1 and before saved the memory with the chain whose newest main
    // key had signed the index, and did not name that key.
    for memory in &mut memories {
        memory
            .key
            .get_or_insert_with(|| keys.main().id().to_string());
    }
    let mut save_failed = false;
    for _ in 0..MAX_ROTATIONS {
        let next = keys.generation() + 1;
        let name = format!("keys/keys-{next}.json");
        let Some(keys_json) = location.fetch(&name, MAX_KEYS_BYTES)? else {
            break;
        };
        let backup = location
            .fetch(&format!("{name}.backup.minisig"), MAX_SIGNATURE_BYTES)?
            .ok_or_else(|| data(format!("{name} has no backup signature")))?;
        let main = location.fetch(&format!("{name}.main.minisig"), MAX_SIGNATURE_BYTES)?;
        let backup = String::from_utf8_lossy(&backup).into_owned();
        let main = main.map(|m| String::from_utf8_lossy(&m).into_owned());
        let (set, kind) = keys
            .rotate(Rotation::new(&keys_json, &backup).main_signature(main.as_deref()))
            .map_err(keys_failure)?;
        if let RotationKind::MainKeyReplaced { revoked } = kind {
            crate::report::warn(format!(
                "the marketplace's main key {revoked} was revoked and replaced (keys generation \
                 {next})"
            ));
        }
        keys = set;
        // Kept only as the exact bytes verified; keys files are JSON, so
        // UTF-8.
        if let Ok(keys_json) = String::from_utf8(keys_json) {
            chain.push(CachedRotation {
                keys_json,
                main_signature: main,
                backup_signature: backup,
            });
            // Saved now, so what this generation revokes stays revoked
            // whatever the rest of the walk and the index turn out to be.
            state.chains.insert(root_id.clone(), chain.clone());
            if let Some(memory) = newest(&memories, &keys) {
                state.accepted.insert(root_id.clone(), memory);
                state.markets.remove(&key);
            }
            if let Err(failure) = state.save(dir)
                && !std::mem::replace(&mut save_failed, true)
            {
                crate::report::warn(failure.message);
            }
        }
    }
    let last = newest(&memories, &keys).filter(|memory| !is_revoked(memory, &keys));

    let index = location
        .fetch("index.json", MAX_INDEX_BYTES)?
        .ok_or_else(|| {
            input(format!(
                "no index.json in the marketplace at {}",
                location.shown()
            ))
        })?;
    let signature = location
        .fetch("index.json.minisig", MAX_SIGNATURE_BYTES)?
        .ok_or_else(|| {
            data(format!(
                "the marketplace at {} has no index.json.minisig",
                location.shown()
            ))
        })?;
    let signature = String::from_utf8_lossy(&signature);
    let last = last.as_ref().map(|memory| &memory.index);
    let verified = verify_index(&keys, &index, &signature, last, SystemTime::now())
        .map_err(|error| stale_keys_hint(error, &keys, &location))?;
    state.accepted.insert(
        root_id.clone(),
        RootMemory {
            index: verified.accepted(),
            key: Some(verified.key_id().to_string()),
        },
    );
    state.markets.remove(&key);
    if chain.is_empty() {
        // Nothing past the root (or a cached chain that did not verify).
        state.chains.remove(&root_id);
    } else {
        state.chains.insert(root_id, chain);
    }
    // Without this, a rollback could not be noticed next time; a directory
    // that cannot be written is still searched.
    if let Err(failure) = state.save(dir)
        && !save_failed
    {
        crate::report::warn(failure.message);
    }
    Ok(Market {
        location,
        index: verified,
    })
}

/// Walk `cached` from `root`, verifying each generation's signatures as a
/// fetched one is: the newest generation reached and the rotations kept.
/// Generations the root already includes (a newer root compiled in) are
/// skipped.
fn replay(
    root: &KeySet,
    cached: Option<&Vec<CachedRotation>>,
) -> Result<(KeySet, Vec<CachedRotation>), KeyChainError> {
    let mut keys = root.clone();
    let mut kept = Vec::new();
    for rotation in cached.into_iter().flatten() {
        let generation = KeySet::from_json(rotation.keys_json.as_bytes())?.generation();
        if generation <= keys.generation() {
            continue;
        }
        keys = keys.rotate(rotation.rotation())?.0;
        kept.push(rotation.clone());
    }
    Ok((keys, kept))
}

/// An index refused for its key: say when that key is one the chain
/// revoked, or when the location may be missing the next `keys-N.json`.
fn stale_keys_hint(error: IndexError, keys: &KeySet, location: &Location) -> Failure {
    let found = match &error {
        IndexError::Signature(rich_marketplace::SignatureError::WrongKeyId { found, .. }) => *found,
        _ => return index_failure(error),
    };
    let mut failure = index_failure(error);
    let generation = keys.generation();
    if keys.revoked().contains(&found) {
        failure.message.push_str(&format!(
            "; key {found} was revoked by keys generation {generation} or earlier, so the \
             marketplace at {} is stale or is withholding newer keys",
            location.shown()
        ));
    } else {
        failure.message.push_str(&format!(
            "; if the marketplace rotated its keys, {} may be missing keys/keys-{}.json",
            location.shown(),
            generation + 1
        ));
    }
    failure
}

impl Market {
    /// Read and check listing `id`.
    pub(crate) fn listing(&self, id: &str) -> Outcome<VerifiedListing> {
        self.read_listing(id)?.map_err(listing_failure)
    }

    /// A listing as read, its own fault kept apart from the marketplace's.
    fn read_listing(&self, id: &str) -> Outcome<Result<VerifiedListing, ListingError>> {
        let entry = self.index.entry(id).ok_or_else(|| {
            usage(format!(
                "no package {:?} in the marketplace at {}",
                controls::shown(id),
                self.location.shown()
            ))
        })?;
        let bytes = self
            .location
            .fetch(entry.path(), MAX_LISTING_BYTES)?
            .ok_or_else(|| data(format!("{} is missing from the marketplace", entry.path())))?;
        Ok(self.index.read_listing(id, &bytes))
    }

    /// Every listing, by id. A listing of a kind or a format this release
    /// does not know (a newer one's) is left out with a warning, so one new
    /// kind in the marketplace does not stop an older `rich` from searching
    /// the rest.
    pub(crate) fn listings(&self) -> Outcome<Vec<VerifiedListing>> {
        let mut out = Vec::new();
        let mut skipped = Vec::new();
        for id in self.index.listings().keys() {
            match self.read_listing(id)? {
                Ok(listing) => out.push(listing),
                Err(ListingError::UnknownKind(_) | ListingError::UnsupportedSchema(_)) => {
                    skipped.push(controls::shown(id).to_string());
                }
                Err(error) => return Err(listing_failure(error)),
            }
        }
        if !skipped.is_empty() {
            crate::report::warn(format!(
                "left out {} listing(s) of a kind or format this rich does not know (update \
                 rich to see them): {}",
                skipped.len(),
                skipped.join(", ")
            ));
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Checking a WASM module in the sandbox.
// ---------------------------------------------------------------------------

/// The CLI's [`ArtifactChecker`]: with `wasm-plugins`, a module is loaded in
/// the sandbox (`load_wasm_bytes`, the loader `--plugin` uses) and its
/// manifest compared with the listing; the other kinds use the built-in
/// checks.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SandboxChecker;

impl ArtifactChecker for SandboxChecker {
    fn check_wasm(&self, bytes: &[u8], expected: &WasmExpectation<'_>) -> Result<(), CheckError> {
        rich_marketplace::check_wasm_header(bytes)?;
        #[cfg(feature = "wasm-plugins")]
        {
            let label = PathBuf::from(format!("{}-{}.wasm", expected.id, expected.version));
            let plugin = rich_ext::plugin_loading::load_wasm_bytes(
                bytes,
                &label,
                &rich_ext::plugin_loading::WasmLimits::default(),
            )
            .map_err(|e| CheckError::host(format!("the module does not load: {e}")))?;
            let abi = plugin.abi();
            let manifest = rich_marketplace::WasmManifest::new(
                &abi.name,
                &abi.version,
                (abi.abi_major, abi.abi_minor),
                abi.capabilities
                    .iter()
                    .map(|c| (c.kind.as_str(), c.name.as_str())),
            );
            rich_marketplace::compare_wasm_manifest(&manifest, expected)
        }
        #[cfg(not(feature = "wasm-plugins"))]
        {
            let _ = expected;
            Err(CheckError::host(
                "this build cannot load WASM plugins; it needs the wasm-plugins feature",
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// Loading what is installed, on every run.
// ---------------------------------------------------------------------------

/// Whether anything may be installed: the lockfile exists. One stat, so a
/// run with nothing installed does no more.
pub(crate) fn has_installed() -> bool {
    plugin_dir(None).is_some_and(|dir| dir.join(LOCKFILE_NAME).is_file())
}

/// The install directory and the installed, enabled entries of `kind`, or
/// nothing (with why, when the lockfile or state cannot be read). Nothing
/// installed costs one missing-file check.
fn installed_entries(kind: Kind, what: &str) -> (Option<(PathBuf, Vec<LockEntry>)>, Vec<String>) {
    let mut warnings = Vec::new();
    let Some(dir) = plugin_dir(None) else {
        return (None, warnings);
    };
    let lock_path = dir.join(LOCKFILE_NAME);
    if !lock_path.is_file() {
        return (None, warnings);
    }
    let lockfile = match Lockfile::load(&lock_path) {
        Ok(lockfile) => lockfile,
        Err(error) => {
            warnings.push(format!("installed {what} are not loaded: {error}"));
            return (None, warnings);
        }
    };
    let state = match State::load(&dir) {
        Ok(state) => state,
        Err(failure) => {
            warnings.push(format!(
                "installed {what} are not loaded: {}",
                failure.message
            ));
            return (None, warnings);
        }
    };
    let wanted: Vec<LockEntry> = lockfile
        .entries()
        .filter(|e| e.kind() == kind && state.is_enabled(e.id()))
        .cloned()
        .collect();
    (Some((dir, wanted)), warnings)
}

/// The installed, enabled WASM plugins, each read once and checked against
/// the lockfile, then loaded from the bytes checked. `skip` names plugins
/// already loaded (`--plugin PATH` wins over an installed copy). Nothing
/// installed costs one missing-file check. A plugin that fails is not
/// loaded and is named in a warning: a changed file is refused.
pub(crate) fn installed_plugins(skip: &[String]) -> (Vec<RuntimePlugin>, Vec<String>) {
    let mut plugins = Vec::new();
    let (found, mut warnings) = installed_entries(Kind::WasmPlugin, "plugins");
    let Some((dir, wanted)) = found else {
        return (plugins, warnings);
    };
    let wanted: Vec<&LockEntry> = wanted
        .iter()
        .filter(|e| !skip.iter().any(|s| s == e.id()))
        .collect();
    if wanted.is_empty() {
        return (plugins, warnings);
    }
    if !RuntimeKind::Wasm.supported() {
        let ids: Vec<&str> = wanted.iter().map(|e| e.id()).collect();
        warnings.push(format!(
            "installed WASM plugins ({}) are not loaded: this build lacks the wasm-plugins \
             feature",
            ids.join(", ")
        ));
        return (plugins, warnings);
    }
    for entry in wanted {
        match load_entry(&dir, entry) {
            Ok(plugin) => plugins.push(plugin),
            Err(message) => warnings.push(format!(
                "plugin {} is not loaded: {message}; `rich plugin verify` checks every installed \
                 file",
                entry.id()
            )),
        }
    }
    (plugins, warnings)
}

/// The installed, enabled micro packs, as `(id, file)`, for micro's
/// registry to load into the user layer. Each file is checked against the
/// lockfile first: one that changed on disk is left out and named in a
/// warning. micro reads an archive by path, and reads an asset's images
/// from it again when they are drawn, so the check is made when the
/// registry loads, not on every read.
#[cfg_attr(not(feature = "art"), allow(dead_code))]
pub(crate) fn installed_micro_packs() -> (Vec<(String, PathBuf)>, Vec<String>) {
    let mut packs = Vec::new();
    let (found, mut warnings) = installed_entries(Kind::MicroPack, "micro packs");
    let Some((dir, wanted)) = found else {
        return (packs, warnings);
    };
    for entry in wanted {
        match entry.verify(&dir) {
            Ok(_) => packs.push((entry.id().to_string(), entry.file(&dir))),
            Err(error) => warnings.push(format!(
                "micro pack {} is not loaded: {error}; `rich plugin verify` checks every \
                 installed file",
                entry.id()
            )),
        }
    }
    (packs, warnings)
}

/// The installed, enabled theme `id`, as `name -> style` bindings, for
/// `--theme NAME` when the config has no theme of that name. The file is
/// read once and checked against the lockfile, and the bytes checked are
/// parsed: one that changed on disk, or no longer parses, is not used and
/// is named in a warning. `None` when no such theme is installed and
/// enabled.
pub(crate) fn installed_theme(id: &str) -> (Option<BTreeMap<String, String>>, Vec<String>) {
    let (found, mut warnings) = installed_entries(Kind::Theme, "themes");
    let Some((dir, wanted)) = found else {
        return (None, warnings);
    };
    let Some(entry) = wanted.iter().find(|e| e.id() == id) else {
        return (None, warnings);
    };
    let styles = entry
        .verify(&dir)
        .map_err(|error| error.to_string())
        .and_then(|bytes| theme_bindings(&bytes));
    match styles {
        Ok(styles) => (Some(styles), warnings),
        Err(error) => {
            warnings.push(format!(
                "theme {id} is not loaded: {error}; `rich plugin verify` checks every installed \
                 file"
            ));
            (None, warnings)
        }
    }
}

/// A `[styles]` theme file's bindings, each one `--theme-style` accepts.
fn theme_bindings(bytes: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
    let theme = rich::Theme::from_file(text, false).map_err(|error| error.to_string())?;
    let mut styles = BTreeMap::new();
    for name in theme.names() {
        let Some(style) = theme.get(name) else {
            continue;
        };
        let definition = style.definition();
        super::config::validate_theme_binding(name, &definition)?;
        styles.insert(name.to_owned(), definition);
    }
    Ok(styles)
}

#[cfg(feature = "wasm-plugins")]
fn load_entry(dir: &Path, entry: &LockEntry) -> Result<RuntimePlugin, String> {
    let bytes = entry.verify(dir).map_err(|e| e.to_string())?;
    let plugin = rich_ext::plugin_loading::load_wasm_bytes(
        &bytes,
        &entry.file(dir),
        &rich_ext::plugin_loading::WasmLimits::default(),
    )
    .map_err(|e| e.to_string())?;
    if plugin.abi().name != entry.id() {
        return Err(format!(
            "its manifest names {:?}, but it is installed as {}",
            plugin.abi().name,
            entry.id()
        ));
    }
    Ok(plugin)
}

#[cfg(not(feature = "wasm-plugins"))]
fn load_entry(_: &Path, _: &LockEntry) -> Result<RuntimePlugin, String> {
    Err("this build lacks the wasm-plugins feature".into())
}

// ---------------------------------------------------------------------------
// Showing packages.
// ---------------------------------------------------------------------------

/// One line of listing text, safe to print.
pub(crate) fn line(text: &str) -> String {
    crate::controls::visible_line(text)
}

fn escape(text: &str) -> String {
    rich::markup::escape(&line(text))
}

pub(crate) fn tier_meaning(tier: Tier) -> &'static str {
    match tier {
        Tier::Official => "rs-rich's own, built from its repository",
        Tier::Reviewed => "a maintainer reviewed the source and rebuilt the same artifact",
        _ => "checked by the marketplace's CI only, not reviewed",
    }
}

/// The tier as a marker that reads the same without colour: `✓ official`,
/// `approved` (the `reviewed` tier) or `community`. Only ever made from a
/// listing's `tier`.
pub(crate) fn tier_label(tier: Tier) -> &'static str {
    match tier {
        Tier::Official => "✓ official",
        Tier::Reviewed => "approved",
        _ => "community",
    }
}

/// The tier's name as people see it; a listing and the reports say
/// `reviewed`, shown as Approved.
pub(crate) fn tier_display(tier: Tier) -> &'static str {
    match tier {
        Tier::Official => "Official",
        Tier::Reviewed => "Approved",
        _ => "Community",
    }
}

/// The maintainers' pick, as a marker that reads the same without colour.
pub(crate) const RECOMMENDED_LABEL: &str = "★ recommended";

/// [`tier_marker`], and `★ recommended` under it for a recommended
/// listing. Only ever made from the listing's `tier` and `recommended`.
pub(crate) fn marks(listing: &Listing) -> String {
    let mut text = tier_marker(listing.tier());
    if listing.recommended().is_some() {
        text.push_str(&format!("\n[bold magenta]{RECOMMENDED_LABEL}[/]"));
    }
    text
}

/// The `Recommended` row: since when, and the maintainer's note.
pub(crate) fn recommended_text(recommended: &rich_marketplace::Recommended) -> String {
    format!(
        "{RECOMMENDED_LABEL} since {}: {}",
        recommended.since(),
        recommended.note()
    )
}

/// [`tier_label`] as markup: official in green, approved plain, community
/// in yellow.
pub(crate) fn tier_marker(tier: Tier) -> String {
    match tier {
        Tier::Official => format!("[bold green]{}[/]", tier_label(tier)),
        Tier::Reviewed => tier_label(tier).to_string(),
        _ => format!("[yellow]{}[/]", tier_label(tier)),
    }
}

/// A listing's repository as `host/owner/repo`, without the scheme.
pub(crate) fn repository_source(repository: &str) -> String {
    let rest = repository
        .strip_prefix("https://")
        .unwrap_or(repository)
        .trim_end_matches('/');
    line(rest.strip_suffix(".git").unwrap_or(rest))
}

/// Who publishes a listing's repository: the owner of a
/// `host/owner/...` repository, else its host.
pub(crate) fn repository_owner(repository: &str) -> String {
    let source = repository_source(repository);
    let mut parts = source.split('/');
    let host = parts.next().unwrap_or_default().to_string();
    parts
        .next()
        .filter(|owner| !owner.is_empty())
        .map_or(host, str::to_string)
}

/// The longest author name shown, and how many are named before "and N
/// more".
const MAX_AUTHOR_CHARS: usize = 40;
const MAX_AUTHORS: usize = 3;

/// "Authored by …": `rs-rich` for an official package; otherwise the
/// listing's own `authors` (its claim, in quotes when it names rs-rich, cut
/// short) or the repository's owner, then the repository it comes from.
pub(crate) fn authored_by(listing: &Listing) -> String {
    format!("Authored by {}", authors_text(listing))
}

/// [`authored_by`] without its first words, for a row named "Authored by".
pub(crate) fn authors_text(listing: &Listing) -> String {
    if listing.tier() == Tier::Official {
        return "rs-rich".into();
    }
    let mut names: Vec<String> = listing
        .authors()
        .iter()
        .take(MAX_AUTHORS)
        .map(|author| {
            let author = line(author);
            let mut short: String = author.chars().take(MAX_AUTHOR_CHARS).collect();
            if short.len() < author.len() {
                short.push('…');
            }
            if short.to_lowercase().contains("rs-rich") {
                format!("\"{short}\"")
            } else {
                short
            }
        })
        .collect();
    if listing.authors().len() > MAX_AUTHORS {
        names.push(format!(
            "and {} more",
            listing.authors().len() - MAX_AUTHORS
        ));
    }
    if names.is_empty() {
        names.push(repository_owner(listing.repository()));
    }
    format!(
        "{} from {}",
        names.join(", "),
        repository_source(listing.repository())
    )
}

/// Who publishes a package, by its tier: rs-rich for an official one, the
/// repository's owner otherwise.
pub(crate) fn publisher(listing: &Listing) -> String {
    let owner = repository_owner(listing.repository());
    match listing.tier() {
        Tier::Official => "Official: built and published by rs-rich".into(),
        Tier::Reviewed => format!(
            "Approved: published by {owner}, not by rs-rich; a maintainer read its source and \
             rebuilt it"
        ),
        _ => format!(
            "Community: published by {owner}, not by rs-rich. Made by its author: check its \
             source and permissions"
        ),
    }
}

/// A grid or preview row's value as markup: escaped, with the `Tier` row's
/// leading [`tier_label`] coloured as [`tier_marker`].
pub(crate) fn row_markup(key: &str, value: &str) -> String {
    if key == "Recommended"
        && let Some(rest) = value.strip_prefix(RECOMMENDED_LABEL)
    {
        return format!("[bold magenta]{RECOMMENDED_LABEL}[/]{}", escape(rest));
    }
    if key == "Tier" {
        for tier in [Tier::Official, Tier::Reviewed, Tier::Community] {
            if let Some(rest) = value.strip_prefix(tier_label(tier)) {
                return format!("{}{}", tier_marker(tier), escape(rest));
            }
        }
    }
    escape(value)
}

pub(crate) fn requires_text(requires: &Requires) -> String {
    match requires {
        Requires::Abi { major, minor } => format!("plugin ABI {major}.{minor}"),
        Requires::PluginApi(requirement) => format!("rs-rich-plugin-api {requirement}"),
        Requires::MicroSchema(n) => format!("micro pack schema {n}"),
        Requires::ThemeFormat(n) => format!("theme format {n}"),
        Requires::Acp(n) => format!("Agent Client Protocol {n}"),
        _ => "unknown".into(),
    }
}

fn requires_json(requires: &Requires) -> Value {
    match requires {
        Requires::Abi { major, minor } => json!({"abi": format!("{major}.{minor}")}),
        Requires::PluginApi(requirement) => json!({"plugin_api": requirement.to_string()}),
        Requires::MicroSchema(n) => json!({"micro_schema": n}),
        Requires::ThemeFormat(n) => json!({"theme_format": n}),
        _ => Value::Null,
    }
}

pub(crate) fn capabilities_text(version: &ListedVersion) -> String {
    version
        .capabilities()
        .iter()
        .map(|c| format!("{} {}", c.kind(), c.name()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn permissions_text(kind: Kind, version: &ListedVersion) -> String {
    if version.permissions().is_empty() {
        return match kind {
            Kind::WasmPlugin => {
                "none (sandboxed: no files, network, clock or processes)".to_string()
            }
            Kind::Crate => "none declared".to_string(),
            _ => "none (data only)".to_string(),
        };
    }
    let mut text = version.permissions().join(", ");
    if kind == Kind::Crate {
        text.push_str(" (declared, not enforced: native code runs with your rights)");
    }
    text
}

fn version_json(listing: &Listing, version: &ListedVersion, host: &Host) -> Value {
    json!({
        "version": version.version().to_string(),
        "published": version.published(),
        "requires": requires_json(version.requires()),
        "compatible": host.check(listing.kind(), version).is_ok(),
        "artifact": {
            "url": version.artifact().url(),
            "sha256": version.artifact().sha256(),
            "size": version.artifact().size(),
        },
        "source_revision": version.source_revision(),
        "capabilities": version.capabilities().iter()
            .map(|c| json!({"kind": c.kind(), "name": c.name()})).collect::<Vec<_>>(),
        "permissions": version.permissions(),
        "yanked": version.yanked().is_some(),
        "yank_reason": version.yanked(),
    })
}

fn listing_json(listing: &VerifiedListing, host: &Host, installed: Option<&LockEntry>) -> Value {
    let candidate = resolve(listing, host, &Request::Newest).ok();
    json!({
        "id": listing.id(),
        "kind": listing.kind().as_str(),
        "name": listing.name(),
        "description": listing.description(),
        "tier": listing.tier().as_str(),
        "tier_label": tier_display(listing.tier()),
        "recommended": listing.recommended().map(|r| json!({"since": r.since(), "note": r.note()})),
        "license": listing.license(),
        "authors": listing.authors(),
        "repository": listing.repository(),
        "homepage": listing.homepage(),
        "keywords": listing.keywords(),
        "crate": listing.crate_info().map(|c| json!({"name": c.name(), "features": c.features()})),
        "installable": listing.kind().is_installable(),
        "candidate": candidate.map(|v| v.version().to_string()),
        "installed": installed.map(|e| e.version().to_string()),
        "versions": listing.versions().iter().map(|v| version_json(listing, v, host)).collect::<Vec<_>>(),
    })
}

/// `cargo add` for a crate listing.
pub(crate) fn cargo_add(listing: &Listing, version: &ListedVersion) -> String {
    let name = listing.crate_info().map_or(listing.id(), |c| c.name());
    let mut command = format!("cargo add {name}@={}", version.version());
    if let Some(features) = listing.crate_info().map(|c| c.features())
        && !features.is_empty()
    {
        command.push_str(&format!(" --features {}", features.join(",")));
    }
    command
}

fn crate_refusal(listing: &VerifiedListing) -> Failure {
    let version = resolve(listing, &host(), &Request::Newest)
        .ok()
        .or_else(|| listing.verified_versions().next());
    let name = listing.crate_info().map_or(listing.id(), |c| c.name());
    match version {
        Some(version) => usage(format!(
            "{} is a Cargo crate ({name} {}); add it to your program:\n    {}",
            listing.id(),
            version.version(),
            cargo_add(listing, &version)
        )),
        None => usage(format!(
            "{} is a Cargo crate ({name}), which is listed only and never installed",
            listing.id()
        )),
    }
}

/// A key/value grid.
fn grid(rows: &[(&str, String)], no_color: bool) -> String {
    let mut table = rich::Table::grid().padding(0, 2, 0, 0);
    table.add_column("");
    table.add_column_with(
        Text::default(),
        rich::ColumnOptions::default().overflow(rich::Overflow::Fold),
    );
    for (key, value) in rows {
        let value: Vec<String> = value.lines().map(|l| row_markup(key, l)).collect();
        table.add_row(&[&format!("[bold]{key}[/]"), &value.join("\n")]);
    }
    cli_spec::render(&table, no_color) + "\n"
}

/// A table of markup cells: the caller escapes what it did not write.
fn table(columns: &[&str], rows: &[Vec<String>], no_color: bool) -> String {
    let mut table = rich::Table::new();
    for column in columns {
        table.add_column(*column);
    }
    for row in rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        table.add_row(&cells);
    }
    cli_spec::render(&table, no_color) + "\n"
}

/// What an install shows before it asks.
pub(crate) fn provenance(
    listing: &VerifiedListing,
    version: &ListedVersion,
) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        (
            "Package",
            format!(
                "{} {} ({})",
                listing.id(),
                version.version(),
                listing.kind()
            ),
        ),
        ("Name", listing.name().to_string()),
        (
            "Tier",
            format!(
                "{}: {}",
                tier_label(listing.tier()),
                tier_meaning(listing.tier())
            ),
        ),
        ("Publisher", publisher(listing)),
        ("Authored by", authors_text(listing)),
        ("Source", listing.repository().to_string()),
    ];
    if let Some(recommended) = listing.recommended() {
        rows.push(("Recommended", recommended_text(recommended)));
    }
    if let Some(revision) = version.source_revision() {
        rows.push(("Revision", revision.to_string()));
    }
    rows.push(("Artifact", version.artifact().url().to_string()));
    rows.push(("SHA-256", version.artifact().sha256().to_string()));
    rows.push(("Size", format!("{} bytes", version.artifact().size())));
    rows.push(("Requires", requires_text(version.requires())));
    rows.push(("Capabilities", capabilities_text(version)));
    rows.push(("Permissions", permissions_text(listing.kind(), version)));
    rows.push(("License", listing.license().to_string()));
    if let Some(reason) = version.yanked() {
        rows.push(("Yanked", reason.to_string()));
    }
    rows
}

/// Ask `question` on the terminal; `--yes` answers yes. Without a terminal
/// and without `--yes`, nothing is asked and nothing is done.
pub(crate) fn confirm(question: &str, options: &Options) -> Outcome<bool> {
    if options.yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Err(input(format!(
            "{question} needs an answer, and there is no terminal to ask on; pass --yes"
        )));
    }
    eprint!("{question} [y/N] ");
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|e| input(format!("cannot read the answer: {e}")))?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

// ---------------------------------------------------------------------------
// The commands.
// ---------------------------------------------------------------------------

fn lockfile(options: &Options, dir: &Path) -> Outcome<Lockfile> {
    let lockfile = Lockfile::load(&dir.join(LOCKFILE_NAME)).map_err(lockfile_failure)?;
    let skipped: Vec<_> = lockfile.skipped().map(controls::shown).collect();
    if !skipped.is_empty() {
        warn(
            options,
            format!(
                "{} installed package(s) of a kind or tier this rich does not know are kept but \
                 not loaded (update rich to use them): {}",
                skipped.len(),
                skipped.join(", ")
            ),
        );
    }
    Ok(lockfile)
}

/// The marketplace's own web site: where `rich plugin search` points first
/// when nothing matches, and `rich plugin --help`'s "On the web".
pub(crate) const MARKETPLACE_SITE: &str = "https://marketplace.buchochelliq-labs.com/";

/// The docs site's Marketplace page, the second place on the web.
pub(crate) const MARKETPLACE_PAGE: &str =
    "https://buchochelliq-labs.github.io/rs-rich-cli/latest/marketplace/";

/// Whether `listing` is one `search` shows: of `--kind` and `--tier` when
/// given, recommended for `--recommended`, and with every word of `query` (lower-cased) in its id, name,
/// description, keywords, authors, crate, kind or any version's
/// capabilities.
pub(crate) fn search_matches(listing: &Listing, query: &str, options: &Options) -> bool {
    if options.kind.is_some_and(|k| k != listing.kind())
        || options.tier.is_some_and(|t| t != listing.tier())
        || (options.recommended && listing.recommended().is_none())
    {
        return false;
    }
    let mut fields = vec![
        listing.id(),
        listing.name(),
        listing.description(),
        listing.kind().as_str(),
    ];
    fields.extend(listing.keywords().iter().map(String::as_str));
    fields.extend(listing.authors().iter().map(String::as_str));
    if let Some(info) = listing.crate_info() {
        fields.push(info.name());
    }
    for version in listing.versions() {
        for capability in version.capabilities() {
            fields.push(capability.kind());
            fields.push(capability.name());
        }
    }
    let haystack = fields.join("\n").to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

/// `search [QUERY] [--kind KIND] [--tier TIER]`: every listing that
/// [`search_matches`].
fn search(options: &Options) -> Outcome<Done> {
    let dir = require_dir(options)?;
    let mut state = State::load(&dir)?;
    let market = open(options, &dir, &mut state)?;
    let lock = lockfile(options, &dir)?;
    let query = options.positionals.join(" ").to_lowercase();
    let host = host();
    let by_downloads = options.sort.as_deref() == Some("downloads");
    let stats = if by_downloads {
        let stats = stats::load(&market.location);
        if stats.is_none() {
            notice(
                options,
                format!(
                    "the marketplace's stats.json is not available; sorted by id ({})",
                    stats::stats_source(&market.location)
                ),
            );
        }
        stats
    } else {
        None
    };
    let mut listings = market.listings()?;
    if let Some(stats) = &stats {
        // Most downloaded first; not counted last; then by id.
        listings.sort_by(|a, b| {
            let (x, y) = (stats.total(a.id()), stats.total(b.id()));
            y.cmp(&x).then_with(|| a.id().cmp(b.id()))
        });
    }
    let mut rows = Vec::new();
    let mut found = Vec::new();
    for listing in listings {
        if !search_matches(&listing, &query, options) {
            continue;
        }
        let installed = lock.get(listing.id());
        let candidate = resolve(&listing, &host, &Request::Newest)
            .map(|v| v.version().to_string())
            .unwrap_or_else(|_| "none for this host".into());
        let mut row = vec![
            escape(listing.id()),
            escape(listing.kind().as_str()),
            marks(&listing),
            escape(&candidate),
            escape(&installed.map_or_else(String::new, |e| e.version().to_string())),
        ];
        let mut value = listing_json(&listing, &host, installed);
        if let Some(stats) = &stats {
            row.push(
                stats
                    .total(listing.id())
                    .map_or_else(|| "-".to_string(), |n| n.to_string()),
            );
            value["stats"] = stats.package_json(listing.id());
        }
        row.push(format!(
            "{}\n[dim]{}[/]",
            escape(listing.description()),
            escape(&authored_by(&listing))
        ));
        rows.push(row);
        found.push(value);
    }
    let mut columns = vec!["Id", "Kind", "Tier", "Version", "Installed"];
    if stats.is_some() {
        columns.push("Downloads");
    }
    columns.push("Description");
    let text = if rows.is_empty() {
        format!(
            "No packages match. Try fewer words, or browse every package with `rich plugin \
             browse`, or on the web: {MARKETPLACE_SITE} (or the docs' {MARKETPLACE_PAGE})\n"
        )
    } else {
        table(&columns, &rows, options.no_color)
    };
    Ok(Done::new(
        text,
        json!({
            "marketplace": market.location.shown(),
            "index_serial": market.index.serial(),
            "packages": found,
        }),
    ))
}

fn one_id(options: &Options, what: &str) -> Outcome<String> {
    match options.positionals.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err(usage(format!("rich plugin {what} needs a package ID"))),
        _ => Err(usage(format!("rich plugin {what} takes one package ID"))),
    }
}

/// `info ID`: a listing, its versions and what this host would install.
fn info(options: &Options) -> Outcome<Done> {
    let id = one_id(options, "info")?;
    let dir = require_dir(options)?;
    let mut state = State::load(&dir)?;
    let market = open(options, &dir, &mut state)?;
    let listing = market.listing(&id)?;
    let lock = lockfile(options, &dir)?;
    let installed = lock.get(&id);
    if let Some(entry) = installed {
        let listed = listing
            .versions()
            .iter()
            .find(|v| v.version() == entry.version());
        state.note_yank(&id, &entry.version().to_string(), listed);
        let _ = state.save(&dir);
    }
    let host = host();
    let candidate = resolve(&listing, &host, &Request::Newest);
    let mut rows = vec![
        ("Name", listing.name().to_string()),
        ("Kind", listing.kind().to_string()),
        (
            "Tier",
            format!(
                "{}: {}",
                tier_label(listing.tier()),
                tier_meaning(listing.tier())
            ),
        ),
        ("Publisher", publisher(&listing)),
        ("Authored by", authors_text(&listing)),
    ];
    if let Some(recommended) = listing.recommended() {
        rows.push(("Recommended", recommended_text(recommended)));
    }
    rows.extend([
        ("Description", listing.description().to_string()),
        ("License", listing.license().to_string()),
        ("Repository", listing.repository().to_string()),
    ]);
    if let Some(homepage) = listing.homepage() {
        rows.push(("Homepage", homepage.to_string()));
    }
    match &candidate {
        Ok(version) => {
            rows.push(("Newest", format!("{} (suits this host)", version.version())));
            rows.push(("Capabilities", capabilities_text(version)));
            rows.push(("Permissions", permissions_text(listing.kind(), version)));
            if listing.kind() == Kind::Crate {
                rows.push(("Add with", cargo_add(&listing, version)));
            }
        }
        Err(error) => rows.push(("Newest", error.to_string())),
    }
    if let Some(entry) = installed {
        rows.push(("Installed", entry.version().to_string()));
    }
    // Display-only: read after everything above is decided, and never
    // consulted by install, update or verify.
    let stats = stats::load(&market.location);
    if let Some(stats) = &stats {
        let versions: Vec<String> = listing
            .versions()
            .iter()
            .map(|v| v.version().to_string())
            .collect();
        rows.extend(stats.rows(listing.id(), &versions));
    }
    let mut text = format!("{}\n\n", line(listing.id()));
    text.push_str(&grid(&rows, options.no_color));
    let versions: Vec<Vec<String>> = listing
        .versions()
        .iter()
        .map(|v| {
            [
                v.version().to_string(),
                v.published().to_string(),
                requires_text(v.requires()),
                match host.check(listing.kind(), v) {
                    Ok(()) => "yes".into(),
                    Err(reason) => reason.to_string(),
                },
                v.yanked().map(str::to_string).unwrap_or_default(),
            ]
            .iter()
            .map(|cell| escape(cell))
            .collect()
        })
        .collect();
    text.push('\n');
    text.push_str(&table(
        &["Version", "Published", "Requires", "Loads here", "Yanked"],
        &versions,
        options.no_color,
    ));
    let mut result = listing_json(&listing, &host, installed);
    result["stats"] = stats.map_or(Value::Null, |s| s.package_json(listing.id()));
    Ok(Done::new(text, result))
}

/// `ID` or `ID@VERSION`.
fn requested_version(arg: &str) -> Outcome<(String, Request)> {
    match arg.split_once('@') {
        None => Ok((arg.to_string(), Request::Newest)),
        Some((id, version)) => {
            let version = rich_marketplace::semver::Version::parse(version).map_err(|e| {
                usage(format!(
                    "{:?}: not a version: {e}",
                    controls::shown(version)
                ))
            })?;
            Ok((id.to_string(), Request::Exact(version)))
        }
    }
}

fn entry_json(entry: &LockEntry) -> Value {
    json!({
        "id": entry.id(),
        "kind": entry.kind().as_str(),
        "version": entry.version().to_string(),
        "tier": entry.tier().as_str(),
        "tier_label": tier_display(entry.tier()),
        "url": entry.url(),
        "sha256": entry.sha256(),
        "size": entry.size(),
        "index_serial": entry.index_serial(),
        "path": entry.path(),
    })
}

/// Show what is about to be installed, ask, and install it. `None` when the
/// user declined.
fn install_version(
    options: &Options,
    dir: &Path,
    market: &Market,
    listing: &VerifiedListing,
    version: VerifiedVersion<'_>,
    verb: &str,
) -> Outcome<Option<LockEntry>> {
    if listing.kind() == Kind::WasmPlugin && !RuntimeKind::Wasm.supported() {
        return Err(usage(format!(
            "{} is a WASM plugin, and this build cannot load WASM plugins; install rs-rich-cli \
             with --features wasm-plugins",
            listing.id()
        )));
    }
    if !options.json || !options.yes {
        eprint!("{}", grid(&provenance(listing, &version), options.no_color));
    }
    let question = format!(
        "{verb} {} {} into {}?",
        listing.id(),
        version.version(),
        dir.display()
    );
    if !confirm(&question, options)? {
        return Ok(None);
    }
    let installer =
        Installer::new(dir, market.location.transport()?, host()).checker(SandboxChecker);
    let entry = installer
        .install(&market.index, version, SystemTime::now())
        .map_err(install_failure)?;
    Ok(Some(entry))
}

/// `install ID[@VERSION]...`.
fn install(options: &Options) -> Outcome<Done> {
    if options.positionals.is_empty() {
        return Err(usage("rich plugin install needs a package ID"));
    }
    let requests = options
        .positionals
        .iter()
        .map(|arg| requested_version(arg))
        .collect::<Outcome<Vec<_>>>()?;
    let dir = require_dir(options)?;
    let mut state = State::load(&dir)?;
    state.writable(&dir)?;
    let market = open(options, &dir, &mut state)?;
    let host = host();
    let mut text = String::new();
    let mut installed = Vec::new();
    for (id, request) in requests {
        let listing = market.listing(&id)?;
        if listing.kind() == Kind::Agent {
            let version = resolve(&listing, &host, &request).map_err(resolve_failure)?;
            let (line, value) = record_agent(options, &dir, &listing, version)?;
            text.push_str(&line);
            installed.push(value);
            continue;
        }
        if !listing.kind().is_installable() {
            return Err(crate_refusal(&listing));
        }
        let version = resolve(&listing, &host, &request).map_err(resolve_failure)?;
        let current = lockfile(options, &dir)?;
        if let Some(entry) = current.get(&id)
            && entry.version() == version.version()
            && entry.sha256() == version.artifact().sha256()
            && entry.verify(&dir).is_ok()
        {
            text.push_str(&format!("{id} {} is already installed\n", entry.version()));
            installed.push(entry_json(entry));
            continue;
        }
        match install_version(options, &dir, &market, &listing, version, "Install")? {
            Some(entry) => {
                state = State::load(&dir)?;
                state.note_yank(&id, &entry.version().to_string(), None);
                state.save(&dir)?;
                text.push_str(&format!(
                    "Installed {} {} ({}, {})\n",
                    entry.id(),
                    entry.version(),
                    entry.kind(),
                    entry.tier()
                ));
                installed.push(entry_json(&entry));
            }
            None => {
                let mut done = Done::new(text, json!({"installed": installed}));
                done.declined = true;
                return Ok(done);
            }
        }
    }
    Ok(Done::new(text, json!({"installed": installed})))
}

/// `install` of an agent: nothing is downloaded and nothing runs; the
/// verified launch command is recorded in `agents.json` for Cornacai, and
/// the install hint is printed for the user to follow. So nothing is asked,
/// but whose agent it is, its tier and its command are shown first, as for
/// a package that installs.
fn record_agent(
    options: &Options,
    dir: &Path,
    listing: &VerifiedListing,
    version: VerifiedVersion<'_>,
) -> Outcome<(String, Value)> {
    let mut agents = load_agents(options, dir)?;
    let mut rows = provenance(listing, &version);
    let Some(agent) = agents.add(version).cloned() else {
        return Err(data(format!("{} lists no launch command", listing.id())));
    };
    let command = agent.argv().join(" ");
    if !options.json {
        rows.push(("Launched as", command.clone()));
        eprint!("{}", grid(&rows, options.no_color));
    }
    agents.save(dir).map_err(|e| agents_failure(dir, e))?;
    let mut text = format!(
        "Recorded agent {} {} ({}): Cornacai offers it as `{}`\n",
        agent.id(),
        agent.version(),
        agent.tier().as_str(),
        line(&command)
    );
    text.push_str(&format!(
        "  Nothing was installed: install the program yourself with: {}\n",
        line(agent.install())
    ));
    if !agent.env().is_empty() {
        text.push_str(&format!("  It reads: {}\n", line(&agent.env().join(", "))));
    }
    let value = json!({
        "id": agent.id(),
        "version": agent.version().to_string(),
        "kind": "agent",
        "tier": agent.tier().as_str(),
        "command": agent.argv(),
        "env": agent.env(),
        "install": agent.install(),
    });
    Ok((text, value))
}

fn agents_failure(dir: &Path, error: rich_marketplace::AgentsError) -> Failure {
    match error {
        // The error names the file itself.
        rich_marketplace::AgentsError::Io { .. } => input(error.to_string()),
        _ => data(format!("{}: {error}", AgentList::path(dir).display())),
    }
}

/// Read `dir`'s agents, saying which entries were left out for breaking
/// their listing's rules (a later save drops them).
fn load_agents(options: &Options, dir: &Path) -> Outcome<AgentList> {
    let agents = AgentList::load(dir).map_err(|e| agents_failure(dir, e))?;
    if !agents.skipped().is_empty() {
        warn(
            options,
            format!(
                "{}: left out {} agent(s) that break their listing's rules, which are not \
                 offered: {}",
                AgentList::path(dir).display(),
                agents.skipped().len(),
                agents
                    .skipped()
                    .iter()
                    .map(|id| controls::shown(id).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    Ok(agents)
}

/// `update [ID...]`: each installed package (or those named) to its newest
/// version for this host, asking first.
fn update(options: &Options) -> Outcome<Done> {
    let dir = require_dir(options)?;
    let lock = lockfile(options, &dir)?;
    let ids: Vec<String> = if options.positionals.is_empty() {
        lock.entries().map(|e| e.id().to_string()).collect()
    } else {
        for id in &options.positionals {
            if lock.get(id).is_none() {
                return Err(usage(format!(
                    "{} is not installed; `rich plugin install {}` installs it",
                    controls::shown(id),
                    controls::shown(id)
                )));
            }
        }
        options.positionals.clone()
    };
    let mut state = State::load(&dir)?;
    state.writable(&dir)?;
    let market = open(options, &dir, &mut state)?;
    let host = host();
    let mut text = String::new();
    let (mut updated, mut current, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for id in ids {
        let Some(entry) = lock.get(&id) else { continue };
        let listing = match market.listing(&id) {
            Ok(listing) => listing,
            Err(failure) if failure.class == ExitClass::Usage => {
                text.push_str(&format!(
                    "{id}: no longer listed; kept at {}\n",
                    entry.version()
                ));
                skipped.push(json!({"id": id, "reason": "not listed"}));
                continue;
            }
            Err(failure) => return Err(failure),
        };
        let listed = listing
            .versions()
            .iter()
            .find(|v| v.version() == entry.version());
        let yanked = listed.and_then(|v| v.yanked().map(str::to_string));
        state.note_yank(&id, &entry.version().to_string(), listed);
        state.save(&dir)?;
        let candidate = match resolve(&listing, &host, &Request::Newest) {
            Ok(candidate) => candidate,
            Err(error) => {
                text.push_str(&format!("{id}: {error}; kept at {}\n", entry.version()));
                skipped.push(json!({"id": id, "reason": error.to_string()}));
                continue;
            }
        };
        let newer = candidate.version() > entry.version();
        let replace_yanked = yanked.is_some() && candidate.version() != entry.version();
        if !newer && !replace_yanked {
            text.push_str(&format!("{id} {} is up to date\n", entry.version()));
            current.push(json!({"id": id, "version": entry.version().to_string()}));
            continue;
        }
        match install_version(options, &dir, &market, &listing, candidate, "Update to")? {
            Some(new) => {
                state = State::load(&dir)?;
                state.note_yank(&id, &new.version().to_string(), None);
                state.save(&dir)?;
                text.push_str(&format!(
                    "Updated {id} {} -> {}\n",
                    entry.version(),
                    new.version()
                ));
                updated.push(json!({
                    "id": id,
                    "from": entry.version().to_string(),
                    "to": new.version().to_string(),
                }));
            }
            None => {
                let mut done = Done::new(
                    text,
                    json!({"updated": updated, "current": current, "skipped": skipped}),
                );
                done.declined = true;
                return Ok(done);
            }
        }
    }
    if text.is_empty() {
        text.push_str("Nothing is installed.\n");
    }
    Ok(Done::new(
        text,
        json!({"updated": updated, "current": current, "skipped": skipped}),
    ))
}

/// `remove ID...`.
fn remove(options: &Options) -> Outcome<Done> {
    if options.positionals.is_empty() {
        return Err(usage("rich plugin remove needs a package ID"));
    }
    let dir = require_dir(options)?;
    let install_dir = rich_marketplace::InstallDir::new(&dir);
    let mut state = State::load(&dir)?;
    state.writable(&dir)?;
    let mut text = String::new();
    let mut removed = Vec::new();
    let mut agents = load_agents(options, &dir)?;
    for id in &options.positionals {
        if agents.remove(id) {
            agents.save(&dir).map_err(|e| agents_failure(&dir, e))?;
            text.push_str(&format!("Forgot agent {}\n", line(id)));
            removed.push(json!({"id": id, "kind": "agent"}));
            continue;
        }
        let entry = install_dir.remove(id).map_err(lockfile_failure)?;
        state.set_enabled(id, true);
        state.yanked.remove(id);
        text.push_str(&format!("Removed {} {}\n", entry.id(), entry.version()));
        removed.push(entry_json(&entry));
    }
    state.save(&dir)?;
    Ok(Done::new(text, json!({"removed": removed})))
}

/// The state of one installed file, with no network.
fn file_status(dir: &Path, entry: &LockEntry) -> (&'static str, Option<String>) {
    match entry.verify(dir) {
        Ok(_) => ("ok", None),
        Err(LockfileError::Missing { .. }) => ("missing", Some("the file is missing".into())),
        Err(LockfileError::Mismatch { .. }) => (
            "changed",
            Some("the file changed on disk; it is not loaded".into()),
        ),
        Err(other) => ("error", Some(other.to_string())),
    }
}

/// `list`: what is installed, with no network.
fn list(options: &Options) -> Outcome<Done> {
    let dir = require_dir(options)?;
    let lock = lockfile(options, &dir)?;
    let state = State::load(&dir)?;
    let mut rows = Vec::new();
    let mut packages = Vec::new();
    for entry in lock.entries() {
        let enabled = state.is_enabled(entry.id());
        let (status, problem) = file_status(&dir, entry);
        let yanked = state.yank_reason(entry);
        let mut note = problem.clone().unwrap_or_default();
        if let Some(reason) = yanked {
            if !note.is_empty() {
                note.push_str("; ");
            }
            note.push_str(&format!("yanked: {reason}"));
        }
        rows.push(vec![
            escape(entry.id()),
            escape(&entry.version().to_string()),
            escape(entry.kind().as_str()),
            tier_marker(entry.tier()),
            if enabled { "yes" } else { "no" }.into(),
            status.into(),
            escape(&note),
        ]);
        let mut value = entry_json(entry);
        value["enabled"] = json!(enabled);
        value["status"] = json!(status);
        value["yank_reason"] = json!(yanked);
        packages.push(value);
    }
    // Agents are recorded, not installed: no file, never disabled.
    let agents = AgentList::load(&dir).unwrap_or_default();
    for agent in agents.agents() {
        rows.push(vec![
            escape(agent.id()),
            escape(&agent.version().to_string()),
            "agent".into(),
            tier_marker(agent.tier()),
            "yes".into(),
            "-".into(),
            escape(&format!("runs `{}`", agent.argv().join(" "))),
        ]);
        packages.push(json!({
            "id": agent.id(),
            "version": agent.version().to_string(),
            "kind": "agent",
            "tier": agent.tier().as_str(),
            "command": agent.argv(),
        }));
    }
    let text = if rows.is_empty() {
        format!("Nothing is installed in {}.\n", dir.display())
    } else {
        table(
            &["Id", "Version", "Kind", "Tier", "Enabled", "File", "Notes"],
            &rows,
            options.no_color,
        )
    };
    Ok(Done::new(
        text,
        json!({"plugin_dir": dir.display().to_string(), "packages": packages}),
    ))
}

/// `enable ID...` and `disable ID...`.
fn set_enabled(options: &Options, enabled: bool) -> Outcome<Done> {
    let verb = if enabled { "enable" } else { "disable" };
    if options.positionals.is_empty() {
        return Err(usage(format!("rich plugin {verb} needs a package ID")));
    }
    let dir = require_dir(options)?;
    let lock = lockfile(options, &dir)?;
    let mut state = State::load(&dir)?;
    state.writable(&dir)?;
    let mut text = String::new();
    let mut changed = Vec::new();
    for id in &options.positionals {
        if lock.get(id).is_none() {
            return Err(usage(format!("{} is not installed", controls::shown(id))));
        }
        state.set_enabled(id, enabled);
        text.push_str(&format!(
            "{} {id}\n",
            if enabled { "Enabled" } else { "Disabled" }
        ));
        changed.push(json!({"id": id, "enabled": enabled}));
    }
    state.save(&dir)?;
    Ok(Done::new(text, json!({"packages": changed})))
}

/// `verify`: every installed file against the lockfile, then every
/// installed version against the current index (still listed, the same
/// hash, and whether it is yanked since).
fn verify(options: &Options) -> Outcome<Done> {
    let dir = require_dir(options)?;
    let lock = lockfile(options, &dir)?;
    let mut problems = Vec::new();
    let mut yanked = Vec::new();
    let mut checked = 0;
    for entry in lock.entries() {
        checked += 1;
        if let (_, Some(problem)) = file_status(&dir, entry) {
            problems.push((entry.id().to_string(), problem));
        }
    }
    let mut serial = None;
    let mut index_problem = None;
    if lock.entries().next().is_some() {
        let mut state = State::load(&dir)?;
        match open(options, &dir, &mut state) {
            Ok(market) => {
                serial = Some(market.index.serial());
                for entry in lock.entries() {
                    let listing = match market.listing(entry.id()) {
                        Ok(listing) => listing,
                        Err(failure) => {
                            problems.push((entry.id().to_string(), failure.message));
                            continue;
                        }
                    };
                    let listed = listing
                        .versions()
                        .iter()
                        .find(|v| v.version() == entry.version());
                    state.note_yank(entry.id(), &entry.version().to_string(), listed);
                    match listed {
                        None => problems.push((
                            entry.id().to_string(),
                            format!("version {} is no longer listed", entry.version()),
                        )),
                        Some(v) if v.artifact().sha256() != entry.sha256() => problems.push((
                            entry.id().to_string(),
                            format!(
                                "the listing's SHA-256 for {} is {}, the lockfile records {}",
                                entry.version(),
                                v.artifact().sha256(),
                                entry.sha256()
                            ),
                        )),
                        Some(v) => {
                            if let Some(reason) = v.yanked() {
                                yanked.push((
                                    entry.id().to_string(),
                                    entry.version().to_string(),
                                    reason.to_string(),
                                ));
                            }
                        }
                    }
                }
                state.save(&dir)?;
            }
            Err(failure) => index_problem = Some(failure),
        }
    }
    let mut text = String::new();
    if checked == 0 {
        text.push_str("Nothing is installed.\n");
    } else {
        text.push_str(&format!(
            "Checked {checked} installed package{}{}.\n",
            if checked == 1 { "" } else { "s" },
            serial.map_or_else(String::new, |s| format!(" against index serial {s}"))
        ));
    }
    for (id, version, reason) in &yanked {
        text.push_str(&format!(
            "{id} {version} is yanked: {}; `rich plugin update {id}` moves to the newest version\n",
            line(reason)
        ));
    }
    for (id, problem) in &problems {
        text.push_str(&format!("{id}: {}\n", line(problem)));
    }
    if let Some(failure) = &index_problem {
        text.push_str(&format!(
            "The marketplace index was not checked: {}\n",
            line(&failure.message)
        ));
    }
    let result = json!({
        "checked": checked,
        "index_serial": serial,
        "problems": problems.iter().map(|(id, p)| json!({"id": id, "problem": p})).collect::<Vec<_>>(),
        "yanked": yanked.iter().map(|(id, v, r)| json!({"id": id, "version": v, "reason": r})).collect::<Vec<_>>(),
        "index_error": index_problem.as_ref().map(|f| f.message.clone()),
    });
    let mut done = Done::new(text, result);
    if !problems.is_empty() {
        // A check that found something: the gate class, as `--check`
        // mismatches are (#964 item 5a).
        done.problem = Some(Failure {
            class: ExitClass::Gate,
            message: format!(
                "{} installed package{} failed verification",
                problems.len(),
                if problems.len() == 1 { "" } else { "s" }
            ),
            kind: Some("mismatch"),
        });
    } else if let Some(failure) = index_problem {
        done.problem = Some(failure);
    }
    Ok(done)
}

// ---------------------------------------------------------------------------
// Shared with `browse`.
// ---------------------------------------------------------------------------

/// The commands `browse` runs on one package, with `id` as the only
/// positional.
#[cfg(feature = "interact")]
pub(crate) fn run_on(options: &Options, command: &str, id: &str) -> Outcome<Done> {
    let options = Options {
        command: command.to_string(),
        positionals: vec![id.to_string()],
        json: false,
        no_color: options.no_color,
        yes: options.yes,
        marketplace: options.marketplace.clone(),
        plugin_dir: options.plugin_dir.clone(),
        keys: options.keys.clone(),
        sort: None,
        kind: None,
        tier: None,
        recommended: false,
        publish: BTreeMap::new(),
    };
    match command {
        "install" => install(&options),
        "update" => update(&options),
        "remove" => remove(&options),
        "enable" => set_enabled(&options, true),
        "disable" => set_enabled(&options, false),
        _ => info(&options),
    }
}

#[cfg(feature = "interact")]
pub(crate) fn open_for_browse(options: &Options) -> Outcome<(PathBuf, Market, Lockfile, State)> {
    let dir = require_dir(options)?;
    let mut state = State::load(&dir)?;
    let market = open(options, &dir, &mut state)?;
    let lock = lockfile(options, &dir)?;
    Ok((dir, market, lock, state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn the_plugin_api_version_is_the_linked_crates() {
        // In the repository, the version restated for the marketplace is
        // the one rs-rich-plugin-api's manifest has.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../rich-plugin-api/Cargo.toml");
        let Ok(manifest) = std::fs::read_to_string(path) else {
            return;
        };
        let version = manifest
            .lines()
            .find_map(|line| line.strip_prefix("version = "))
            .map(|v| v.trim_matches('"'));
        assert_eq!(version, Some(PLUGIN_API_CRATE_VERSION));
        assert_eq!(host().abi_major, rich_ext::plugin::abi::ABI_MAJOR);
    }

    #[test]
    fn locations() {
        assert_eq!(
            Location::parse("https://example.test/m").unwrap(),
            Location::Remote("https://example.test/m/".into())
        );
        assert_eq!(
            Location::parse("file:///tmp/a%20b").unwrap(),
            Location::Local(PathBuf::from("/tmp/a b"))
        );
        assert!(Location::parse("http://example.test/").is_err());
        assert!(matches!(
            Location::parse("some/dir").unwrap(),
            Location::Local(_)
        ));
    }

    #[test]
    fn the_mirror_stays_inside_its_directory() {
        let mirror = ArtifactTransport::Mirror(PathBuf::from("/nonexistent-mirror"));
        for url in [
            "https://example.test/../etc/passwd",
            "https://example.test//x",
            "https://example.test/a\\b",
        ] {
            assert!(
                matches!(mirror.get(url, 10), Err(FetchError::NotFound { .. })),
                "{url}"
            );
        }
        assert!(matches!(
            mirror.get("http://example.test/x", 10),
            Err(FetchError::NotHttps { .. })
        ));
    }

    #[test]
    fn options_parse() {
        let options = parse(&args(&[
            "plugin",
            "install",
            "shout@0.2.0",
            "--yes",
            "--marketplace",
            "m",
        ]))
        .unwrap();
        assert_eq!(options.command, "install");
        assert_eq!(options.positionals, ["shout@0.2.0"]);
        assert!(options.yes);
        assert!(parse(&args(&["plugin", "frob"])).is_err());
        assert!(parse(&args(&["plugin"])).is_err());
        assert!(parse(&args(&["plugin", "list", "--url", "x"])).is_err());
        let (id, request) = requested_version("shout@0.2.0").unwrap();
        assert_eq!(id, "shout");
        assert!(matches!(request, Request::Exact(_)));
        assert!(requested_version("shout@x").is_err());
    }

    #[test]
    fn tier_markers() {
        // Colour only marks what the plain words already say.
        assert_eq!(tier_marker(Tier::Official), "[bold green]✓ official[/]");
        assert_eq!(tier_marker(Tier::Reviewed), "approved");
        assert_eq!(tier_marker(Tier::Community), "[yellow]community[/]");
        assert_eq!(
            row_markup("Tier", "community: [b]x[/b]"),
            "[yellow]community[/]: \\[b]x\\[/b]"
        );
        // Only the Tier row is marked; any other value is escaped as is.
        assert_eq!(row_markup("Name", "✓ official"), "✓ official");
        assert_eq!(
            row_markup("Recommended", "★ recommended since x: [i]"),
            "[bold magenta]★ recommended[/] since x: \\[i]"
        );
        assert_eq!(repository_owner("https://github.com/ada/x.git"), "ada");
        assert_eq!(repository_owner("https://example.test"), "example.test");
        assert_eq!(
            repository_source("https://github.com/ada/x.git/"),
            "github.com/ada/x"
        );
        let options = parse(&args(&["plugin", "search", "--tier", "reviewed"])).unwrap();
        assert_eq!(options.tier, Some(Tier::Reviewed));
        assert!(options.publish.is_empty());
        assert!(parse(&args(&["plugin", "list", "--tier", "official"])).is_err());
    }

    #[test]
    fn state_round_trips() {
        let mut state = State::default();
        state.set_enabled("shout", false);
        state.markets.insert(
            "file:///m".into(),
            MarketState {
                accepted: Some(AcceptedIndex {
                    serial: 3,
                    sha256: "0".repeat(64),
                }),
            },
        );
        state.accepted.insert(
            "057D5BF5EBC4B734".into(),
            RootMemory {
                index: AcceptedIndex {
                    serial: 7,
                    sha256: "1".repeat(64),
                },
                key: Some("057D5BF5EBC4B734".into()),
            },
        );
        state
            .yanked
            .insert("shout".into(), ("0.2.1".into(), "bad".into()));
        state.chains.insert(
            "057D5BF5EBC4B734".into(),
            vec![CachedRotation {
                keys_json: "{\"generation\": 2}".into(),
                main_signature: None,
                backup_signature: "sig".into(),
            }],
        );
        let dir = tempfile::tempdir().unwrap();
        state.save(dir.path()).unwrap();
        assert_eq!(State::load(dir.path()).unwrap(), state);
        assert!(!state.is_enabled("shout"));
    }

    #[test]
    fn a_newer_release_keeps_its_keys_and_its_schema() {
        let dir = tempfile::Builder::new()
            .prefix("rich-state-newer")
            .tempdir()
            .unwrap();
        let path = dir.path().join(STATE_NAME);
        // A later 1.x's file, with a key this release does not know.
        std::fs::write(
            &path,
            r#"{"schema_version": 1, "disabled": ["a"], "revoked": {"root": [3, 4]}}"#,
        )
        .unwrap();
        let mut state = State::load(dir.path()).unwrap();
        state.set_enabled("b", false);
        state.save(dir.path()).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["revoked"], json!({"root": [3, 4]}));
        assert_eq!(written["disabled"], json!(["a", "b"]));
        // A newer schema reads (what it knows), and is never written.
        std::fs::write(
            &path,
            r#"{"schema_version": 2, "disabled": ["a"], "elsewhere": true}"#,
        )
        .unwrap();
        let state = State::load(dir.path()).unwrap();
        assert!(!state.is_enabled("a"));
        let failure = state.save(dir.path()).unwrap_err();
        assert!(
            failure.message.contains("needs a newer rich"),
            "{}",
            failure.message
        );
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("elsewhere")
        );
        // No schema, or an older one, is still refused.
        for text in [r#"{"disabled": []}"#, r#"{"schema_version": 0}"#] {
            std::fs::write(&path, text).unwrap();
            assert!(State::load(dir.path()).is_err(), "{text}");
        }
    }
}
